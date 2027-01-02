//! Sketch text: glyph outlines of a font as lines, conics and cubic splines, so text closes
//! into profiles that can be extruded. TrueType quadratic Béziers are conics with rho = 0.5;
//! OpenType (CFF) cubic Béziers are cubic control splines. Tiny nearly straight
//! hooks are cleaned only when making sketch profiles; other curves stay exact. A glyph's counters (the
//! holes of A, B, 8…) are loops inside its outline; profile detection makes them holes.
//!
//! The default font is embedded (Liberation Sans, SIL OFL 1.1; see `crates/sketch/assets/fonts/liberation-sans/OFL.txt` and
//! ATTRIBUTION.md); [`crate::fonts`] finds others by file path or installed family name. [`TextMetrics`] measures
//! text by the rule that draws it. A line with right-to-left characters (Arabic, Hebrew…) or complex
//! scripts (Devanagari, Bengali, Tamil, Thai…) is ordered by the Unicode bidirectional algorithm and shaped with
//! the font's own rules, so letters join, conjuncts form, and marks sit where the font puts them; every other line
//! is set glyph by glyph, as it always was. Text on paper is laid out by the same rule (`paper_text`).

use cad_geom::det::DetMath;
use cad_geom::rigid::Rigid2;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::Ring;
use solidcraft_geom::prelude::*;

use crate::fonts::fallback::{self, Han, Query};
use crate::fonts::{
    DEFAULT_FONT_FAMILY, FontData, SavedFontNote, check_family, face_at, face_family, find_style_in, font_data_saved, font_data_styled, font_dirs,
    normalize, variable_bold,
};
use crate::link::{LinkGeom, LinkKind, LinkSource, MAX_LINK_ENTITIES};
use crate::model::{Result, Sketch, SketchError};
use crate::text_corners;

/// Most characters in one text.
pub const MAX_TEXT_CHARS: usize = 1000;

/// The words of a text as a sketch keeps them: every line break as people and programs write it (CRLF, a lone CR, NEL,
/// vertical tab, form feed, the Unicode line and paragraph separators) is the one `\n` the layout breaks lines at, and
/// the characters that print nothing but that no font has a glyph for (byte-order mark, word joiner, variation
/// selectors) are left out. Without this each of them was set as the `?` of a missing glyph, a stray mark at the end of
/// every line of a pasted Windows text.
pub fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{85}' | '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            '\u{feff}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}' => {}
            _ => out.push(ch),
        }
    }
    out
}

// Glyph noise may move the outline by at most 0.2% of cap height
// (0.1524 mm for 76.2 mm text). This is a font cleanup, not a kernel tolerance.
const GLYPH_NOISE_FRACTION: f64 = 1.0 / 500.0;

/// A glyph's outline as it is walked: its loops of lines, quadratics (conics of weight 1) and cubics, each point
/// placed by `map`.
struct Outline {
    loops: Vec<Vec<Seg2>>,
    start: Vec2,
    cur: Vec2,
    map: Box<dyn Fn(f32, f32) -> Vec2>,
    noise: f64,
    /// The curves a line stands in for: loop, place in the loop, and the curve itself.
    replacements: Vec<(usize, usize, Seg2)>,
}

/// Whether a glyph's curve is a hook small enough to draw as its chord, clear of the glyph's `others` contours.
fn is_noise(seg: &Seg2, noise: f64, others: &[Vec<Seg2>]) -> bool {
    match *seg {
        Seg2::Cubic { p0, p1, p2, p3 } => solidcraft_geom::cubic_cleanup_chord([p0, p1, p2, p3], noise, others),
        Seg2::Conic { a, apex, b, w: 1.0 } => solidcraft_geom::quadratic_cleanup_chord([a, apex, b], noise, others),
        _ => false,
    }
}

impl Outline {
    fn push(&mut self, seg: Seg2) {
        match self.loops.last_mut() {
            Some(open) => open.push(seg),
            None => self.loops.push(vec![seg]),
        }
    }
    fn line(&mut self, to: Vec2) {
        if self.cur.dist(to) > 1e-9 {
            self.push(Seg2::Line { a: self.cur, b: to });
        }
        self.cur = to;
    }
    fn quad(&mut self, apex: Vec2, to: Vec2) {
        let (a, b) = (self.cur, to);
        let chord = b - a;
        let off = chord.cross(apex - a).abs() / chord.len().max(1e-12);
        if off < 1e-6 || a.dist(b) < 1e-9 {
            self.line(to);
            return;
        }
        let seg = Seg2::Conic { a, apex, b, w: 1.0 };
        if self.straighten(seg) {
            return;
        }
        self.push(seg);
        self.cur = to;
    }
    /// Draws `seg`, from the current point, as a line if it is a hook small enough to be glyph noise. [`Self::finish`]
    /// puts the curve back if another contour lies too near it.
    fn straighten(&mut self, seg: Seg2) -> bool {
        if !is_noise(&seg, self.noise, &[]) {
            return false;
        }
        let loop_index = self.loops.len().saturating_sub(1);
        let index = self.loops.last().map_or(0, Vec::len);
        self.line(seg.end());
        self.replacements.push((loop_index, index, seg));
        true
    }
    /// Closes the last loop if the font left it open. ttf-parser calls `close` before each new contour
    /// but not after a CFF2 glyph's last one (CFF2 has no `endchar`), so that loop would miss its
    /// closing line: a paper scene refuses the glyph, and sketch text loses the edge.
    fn finish(&mut self) {
        if self.loops.last().is_some_and(|l| !l.is_empty()) {
            let s = self.start;
            self.line(s);
        }
        if !self.replacements.is_empty() {
            let mut original = self.loops.clone();
            for &(loop_index, index, curve) in &self.replacements {
                if let Some(seg) = original.get_mut(loop_index).and_then(|l| l.get_mut(index)) {
                    *seg = curve;
                }
            }
            for &(loop_index, index, curve) in &self.replacements {
                let others: Vec<_> = original.iter().enumerate().filter(|(i, _)| *i != loop_index).map(|(_, l)| l.clone()).collect();
                if !is_noise(&curve, self.noise, &others)
                    && let Some(seg) = self.loops.get_mut(loop_index).and_then(|l| l.get_mut(index))
                {
                    *seg = curve;
                }
            }
            self.replacements.clear();
        }
    }
    fn cubic(&mut self, c1: Vec2, c2: Vec2, to: Vec2) {
        let (a, b) = (self.cur, to);
        let chord = b - a;
        let l = chord.len().max(1e-12);
        let off = (chord.cross(c1 - a).abs() / l).max(chord.cross(c2 - a).abs() / l);
        if self.straighten(Seg2::Cubic { p0: a, p1: c1, p2: c2, p3: b }) {
            return;
        }
        // Straight (controls on the chord, between its ends): a line.
        let between = |c: Vec2| (c - a).dot(chord) >= -1e-9 && (c - b).dot(chord) <= 1e-9;
        if a.dist(b) < 1e-9 || (off < 1e-6 && between(c1) && between(c2)) {
            self.line(to);
            return;
        }
        self.push(Seg2::Cubic { p0: a, p1: c1, p2: c2, p3: b });
        self.cur = to;
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = (self.map)(x, y);
        self.loops.push(Vec::new());
        self.start = p;
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = (self.map)(x, y);
        self.line(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = ((self.map)(x1, y1), (self.map)(x, y));
        self.quad(c, p);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = ((self.map)(x1, y1), (self.map)(x2, y2), (self.map)(x, y));
        self.cubic(c1, c2, p);
    }
    fn close(&mut self) {
        let s = self.start;
        self.line(s);
    }
}

/// Where each line of a text sits against its anchor (`at`, or a point of its path).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// The line starts at the anchor.
    #[default]
    Left,
    /// The line is centred on it.
    Center,
    /// The line ends at it.
    Right,
}

impl TextAlign {
    fn is_left(&self) -> bool {
        *self == TextAlign::Left
    }

    /// Where a line `width` mm wide starts, along its baseline from the anchor.
    pub(crate) fn start(self, width: f64) -> f64 {
        match self {
            TextAlign::Left => 0.0,
            TextAlign::Center => -width / 2.0,
            TextAlign::Right => -width,
        }
    }

    /// Where the lines' own anchor lies in a box `width` mm wide, from its left side.
    fn inside(self, width: f64) -> f64 {
        -self.start(width)
    }
}

/// Where a text's block of lines sits up and down against its anchor (`at`, or its path).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextVerticalAlign {
    /// The first line's baseline runs through the anchor.
    #[default]
    Baseline,
    /// The tops of the first line's capitals are at the anchor.
    Top,
    /// The block is centred on it: halfway between the first line's capital tops and the last
    /// line's baseline.
    Middle,
    /// The bottom of the last line's descenders (the tails of g, p and y) is at the anchor.
    Bottom,
}

impl TextVerticalAlign {
    fn is_baseline(&self) -> bool {
        *self == TextVerticalAlign::Baseline
    }

    /// How far up (mm) every baseline moves for a block of `lines` lines at capital height
    /// `height`, `pitch` apart, whose descenders reach `descent` below a baseline.
    fn shift(self, lines: usize, height: f64, pitch: f64, descent: f64) -> f64 {
        let below = lines.saturating_sub(1) as f64 * pitch;
        match self {
            TextVerticalAlign::Baseline => 0.0,
            TextVerticalAlign::Top => -height,
            TextVerticalAlign::Middle => (below - height) / 2.0,
            TextVerticalAlign::Bottom => below + descent,
        }
    }
}

/// How a text is set: the style of its font, where its lines sit, the space between its letters
/// and lines, and the sketch curve its baseline follows (instead of the straight line from `at`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "TextAlign::is_left")]
    pub align: TextAlign,
    #[serde(default, skip_serializing_if = "TextVerticalAlign::is_baseline")]
    pub vertical_align: TextVerticalAlign,
    /// Extra space between letters (mm; negative brings them closer).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub letter_spacing: f64,
    /// The distance between lines as a multiple of the font's own.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub line_spacing: f64,
    /// The width (mm) of the box the lines are laid out in, from the anchor along the baseline;
    /// 0: no box. Lines break between words to fit it, and [`Self::align`] sets them inside it.
    /// A text on a path has none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub width: f64,
    /// The id of a curve of the same sketch the baseline follows (`at` and the angle then do not
    /// place the text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Along the path the other way round, so the text sits on its other side.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            bold: false,
            italic: false,
            align: TextAlign::Left,
            vertical_align: TextVerticalAlign::Baseline,
            letter_spacing: 0.0,
            line_spacing: 1.0,
            width: 0.0,
            path: None,
            reverse: false,
        }
    }
}

impl TextStyle {
    /// Nothing but the defaults (what a text saved before styles had).
    pub fn is_plain(&self) -> bool {
        *self == TextStyle::default()
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

fn one() -> f64 {
    1.0
}

fn is_one(x: &f64) -> bool {
    *x == 1.0
}

/// How far every side of a letter moves outwards where bold is made up, as a part of the capital
/// height: its strokes get a sixteenth of that height heavier, about what a bold face adds.
const HEAVIER: f64 = 1.0 / 32.0;
/// How far a slanted (made-up italic) glyph leans: 12 degrees.
pub(crate) const SLANT_DEG: f64 = 12.0;
/// Largest width (mm) of a text's box.
pub const MAX_BOX_WIDTH: f64 = 1e6;
/// How much wider than its box a line may measure, as a part of the width: rounding alone doesn't
/// break a line when a text is scaled or turned.
const BOX_ROUNDING: f64 = 1e-9;
/// Largest letter spacing (mm either way) and line spacing factor accepted.
const MAX_LETTER_SPACING: f64 = 1e5;
const LINE_SPACING_RANGE: (f64, f64) = (0.05, 100.0);

/// A capital height (mm) text can be set at: finite, above a micrometre and below a kilometre.
pub(crate) fn check_height(height: f64) -> Result<()> {
    if height.is_finite() && height > 1e-6 && height < 1e6 { Ok(()) } else { Err(SketchError::Invalid("text height must be positive".into())) }
}

/// A style's spacing: a finite letter spacing of at most [`MAX_LETTER_SPACING`] either way, and a line spacing in
/// [`LINE_SPACING_RANGE`].
pub(crate) fn check_spacing(style: &TextStyle) -> Result<()> {
    if !(style.letter_spacing.is_finite() && style.letter_spacing.abs() <= MAX_LETTER_SPACING) {
        return Err(SketchError::Invalid("the letter spacing must be a finite length".into()));
    }
    if !(style.line_spacing.is_finite() && (LINE_SPACING_RANGE.0..=LINE_SPACING_RANGE.1).contains(&style.line_spacing)) {
        return Err(SketchError::Invalid(format!(
            "the line spacing must be between {} and {} times the font's",
            LINE_SPACING_RANGE.0, LINE_SPACING_RANGE.1
        )));
    }
    Ok(())
}

/// How a font sets text in a style, read once from its face: the scale for a capital height, the distance between
/// lines, the width of a line and the characters the font has no glyph for. Sketch text is laid out with it, so a
/// line measures what it draws. Kerning stays off, as in sketch text.
pub struct TextMetrics<'a> {
    face: ttf_parser::Face<'a>,
    /// The capital height, in font units.
    cap: f64,
    /// The distance between baselines in font units: ascender to descender, plus the line gap (none when not positive).
    pitch: f64,
    /// What a character the font lacks is set as: its `?`, when it has one.
    fallback: Option<ttf_parser::GlyphId>,
    letter_spacing: f64,
    line_spacing: f64,
    /// How far each side of a glyph moves outwards, in font units, where bold is made up; else 0.
    heavier: f64,
    /// The font's bytes, face index, and optional variable weight (`wght`), for shaping.
    bytes: &'a [u8],
    index: u32,
    /// The weight a variable face is set to (its `wght` axis), which shaping sets too, so a shaped line advances as
    /// its outlines are drawn.
    weight: Option<f32>,
    /// What shaping needs from the font, read the first time a right-to-left line asks (None: the font cannot be shaped).
    shaper: std::cell::OnceCell<Option<harfrust::ShaperData>>,
    /// Whether it sets text on paper, where a number keeps its sign and its unit in text that reads from the right
    /// ([`crate::quantities`]). Sketch text doesn't: a saved model's letters stay where they were.
    pub(crate) on_paper: bool,
}

/// One glyph of a laid-out line: where its origin is along the line, its advance and how far it is raised (marks),
/// in millimetres, and where in the line the characters it sets start (its cluster), in bytes.
pub(crate) struct Glyph {
    pub(crate) id: ttf_parser::GlyphId,
    pub(crate) x: f64,
    pub(crate) advance: f64,
    pub(crate) rise: f64,
    pub(crate) cluster: usize,
}

/// One line laid out: its glyphs in the order they stand along it, left to right, its runs and its width (mm).
pub(crate) struct LaidLine {
    pub(crate) glyphs: Vec<Glyph>,
    pub(crate) runs: Vec<Run>,
    pub(crate) width: f64,
}

/// A stretch of a line in one direction and one font: its glyphs, the bytes of the line they set,
/// which font sets them (0 is the text's own; paper text numbers the ones it falls back to), and
/// whether HarfRust shaped it.
pub(crate) struct Run {
    pub(crate) glyphs: Range<usize>,
    pub(crate) text: Range<usize>,
    pub(crate) rtl: bool,
    pub(crate) face: usize,
    pub(crate) shaped: bool,
}

/// A line being laid out, run by run, left to right.
#[derive(Default)]
pub(crate) struct Laying {
    glyphs: Vec<Glyph>,
    runs: Vec<Run>,
    pen: f64,
    /// The letter spacing the pen has moved past the last glyph.
    gap: f64,
}

impl Laying {
    pub(crate) fn line(self) -> LaidLine {
        LaidLine { width: self.pen - self.gap, glyphs: self.glyphs, runs: self.runs }
    }
}

impl<'a> TextMetrics<'a> {
    /// The face of `font` set in `style`: its letter and line spacing (its bold and italic chose the face).
    pub fn new(font: &'a FontData, style: &TextStyle) -> Result<TextMetrics<'a>> {
        check_spacing(style)?;
        let mut face = ttf_parser::Face::parse(font.bytes(), font.index).map_err(|e| SketchError::Invalid(format!("font: {e}")))?;
        if let Some(weight) = font.weight {
            face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight);
        }
        let cap = cap_height(&face);
        Ok(TextMetrics {
            cap,
            heavier: if font.heavier { cap * HEAVIER } else { 0.0 },
            pitch: f64::from(face.ascender()) - f64::from(face.descender()) + f64::from(face.line_gap()),
            fallback: face.glyph_index('?'),
            letter_spacing: style.letter_spacing,
            line_spacing: style.line_spacing,
            bytes: font.bytes(),
            index: font.index,
            weight: font.weight,
            shaper: std::cell::OnceCell::new(),
            face,
            on_paper: false,
        })
    }

    /// The advance (mm) of a glyph the font moves on by `advance` font units, at `k` mm per unit: a letter made
    /// heavier needs as much more room as it gets wider, a mark needs none.
    fn room(&self, advance: f64, k: f64) -> f64 {
        if advance == 0.0 { 0.0 } else { (advance + 2.0 * self.heavier) * k }
    }

    /// Whether `text` has a diameter sign the font lacks, which is drawn from the bundled symbols.
    fn borrows_diameter(&self, text: &str) -> bool {
        text.contains('⌀') && self.is_missing('⌀')
    }

    /// The capital height text is scaled by, in font units ([`cap_height`]).
    pub(crate) fn cap(&self) -> f64 {
        self.cap
    }

    /// Millimetres per font unit at a capital height of `height` mm.
    pub fn scale(&self, height: f64) -> Result<f64> {
        check_height(height)?;
        Ok(height / self.cap)
    }

    /// The distance between baselines (mm) at a capital height of `height` mm: the font's own (one and a half heights
    /// when it gives none) times the line spacing.
    pub fn line_pitch(&self, height: f64) -> Result<f64> {
        let k = self.scale(height)?;
        let own = if self.pitch > 0.0 { self.pitch * k } else { height * 1.5 };
        Ok(own * self.line_spacing)
    }

    /// How far (mm) the font's descenders reach below a baseline at a capital height of `height` mm (none when the
    /// font gives no descender below it).
    pub fn descent(&self, height: f64) -> Result<f64> {
        Ok((-f64::from(self.face.descender())).max(0.0) * self.scale(height)?)
    }

    /// The width (mm) of one line at a capital height of `height` mm, as it is drawn: from its first glyph's origin to
    /// the end of its last glyph's advance. A line break in it is a character like any other.
    pub fn line_width(&self, line: &str, height: f64) -> Result<f64> {
        let k = self.scale(height)?;
        Ok(self.laid_out(line, k).width)
    }

    pub(crate) fn is_missing(&self, ch: char) -> bool {
        self.face.glyph_index(ch).is_none_or(|g| g.0 == 0)
    }

    /// The characters of one line the font has no glyph for, in order and each time they come: those its character map
    /// lacks (set as its `?`, or left out when it has none) and those it sends to its missing-glyph box (`.notdef`, drawn
    /// as it is).
    pub fn missing(&self, line: &str) -> Vec<char> {
        line.chars().filter(|ch| self.is_missing(*ch)).collect()
    }

    /// The one rule that lays out a line, at `k` mm per font unit: each glyph, where its origin is along the line and
    /// its advance. No kerning; a character the font lacks is set as its `?` (left out when it has none either); the
    /// letter spacing goes between glyphs, not after the last.
    fn glyphs(&self, line: &str, k: f64) -> impl Iterator<Item = Glyph> {
        let mut pen = 0.0f64;
        line.char_indices().filter_map(move |(cluster, ch)| {
            let id = self.face.glyph_index(ch).or(self.fallback)?;
            let advance = self.room(f64::from(self.face.glyph_hor_advance(id).unwrap_or(0)), k);
            let x = pen;
            pen += advance + self.letter_spacing;
            Some(Glyph { id, x, advance, rise: 0.0, cluster })
        })
    }

    /// One line laid out. A line with right-to-left characters or complex scripts (Indic, Southeast Asian…) is
    /// shaped (see [`Self::shaped`]); any other is laid out by [`Self::glyphs`], as one left-to-right run.
    pub(crate) fn laid_out(&self, line: &str, k: f64) -> LaidLine {
        self.laid_out_with_language(line, k, None)
    }

    /// [`Self::laid_out`] with an optional BCP-47 `language` tag for OpenType localized forms (`locl`).
    pub(crate) fn laid_out_with_language(&self, line: &str, k: f64, language: Option<&str>) -> LaidLine {
        if let Some(shaped) = self.shaped(line, k, language) {
            return shaped;
        }
        let glyphs: Vec<Glyph> = self.glyphs(line, k).collect();
        let width = glyphs.last().map(|g| g.x + g.advance).unwrap_or(0.0);
        let runs = vec![Run { glyphs: 0..glyphs.len(), text: 0..line.len(), rtl: false, face: 0, shaped: false }];
        LaidLine { glyphs, runs, width }
    }

    /// The advance of glyph `id` in font units, from the face's `hmtx`.
    pub(crate) fn advance(&self, id: ttf_parser::GlyphId) -> u16 {
        self.face.glyph_hor_advance(id).unwrap_or(0)
    }

    /// The outline of glyph `id` in font units, as loops, by the rule sketch text draws with.
    pub(crate) fn outline(&self, id: ttf_parser::GlyphId) -> Vec<Vec<Seg2>> {
        let map = Box::new(|x: f32, y: f32| Vec2::new(f64::from(x), f64::from(y)));
        let mut ob = Outline { replacements: Vec::new(), loops: Vec::new(), start: Vec2::ZERO, cur: Vec2::ZERO, noise: 0.0, map };
        let _ = self.face.outline_glyph(id, &mut ob);
        ob.finish();
        ob.loops.retain(|l| !l.is_empty());
        ob.loops
    }

    pub(crate) fn units_per_em(&self) -> u16 {
        self.face.units_per_em().max(1)
    }

    pub(crate) fn is_italic(&self) -> bool {
        self.face.is_italic() || self.face.is_oblique()
    }

    /// A line with right-to-left characters or complex scripts, set the way the script needs it: the Unicode
    /// bidirectional algorithm puts its runs in display order, each run is shaped by the font's own rules in its own
    /// direction (joined letters, conjuncts, ligatures, marks attached to their letters), and the glyphs come out left
    /// to right. None for a line without right-to-left or complex-script characters, or when the font cannot be
    /// shaped. Kerning stays off, as in the other lines, and the letter spacing goes after each glyph that has an
    /// advance, not after a mark. A character the font lacks is its missing-glyph box here. Brackets are not mirrored.
    fn shaped(&self, line: &str, k: f64, language: Option<&str>) -> Option<LaidLine> {
        // Nothing below U+0590 is written right to left or uses complex shaping.
        if line.chars().all(|c| u32::from(c) < 0x0590) {
            return None;
        }
        let info = crate::quantities::in_order(line, None, self.on_paper);
        if !info.has_rtl() && !line.chars().any(is_complex_script) {
            return None;
        }
        let mut laying = Laying::default();
        // A line break in the line ends a paragraph of the algorithm; the paragraphs follow one another.
        let runs = info.paragraphs.iter().flat_map(|paragraph| {
            let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
            runs.into_iter().map(move |run| (levels.get(run.start).is_some_and(|l| l.is_rtl()), run))
        });
        for (rtl, run) in runs {
            if rtl {
                self.shape_run(line, run, true, language, k, 0, &mut laying)?;
            } else {
                for piece in split_script_runs(line.get(run.clone())?, run.start) {
                    let piece_complex = line.get(piece.clone()).is_some_and(|s| s.chars().any(is_complex_script));
                    if piece_complex || info.has_rtl() {
                        self.shape_run(line, piece, false, language, k, 0, &mut laying)?;
                    } else {
                        self.plain_run(line, piece, k, 0, &mut laying)?;
                    }
                }
            }
        }
        Some(laying.line())
    }

    /// The bytes `run` of `line`, all in one direction, shaped by the font's own rules for `language` (when given), as
    /// run `face` of `laying`. None when the font cannot be shaped.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shape_run(
        &self,
        line: &str,
        run: Range<usize>,
        rtl: bool,
        language: Option<&str>,
        k: f64,
        face: usize,
        laying: &mut Laying,
    ) -> Option<()> {
        use harfrust::{Direction, Feature, ShapeOptions, ShaperInstance, Tag, UnicodeBuffer};
        let font = harfrust::FontRef::from_index(self.bytes, self.index).ok()?;
        let data = self.shaper.get_or_init(|| Some(harfrust::ShaperData::new(&font))).as_ref()?;
        // A variable face set Bold is shaped at that weight: its advances are the bold outlines' own.
        let instance = self.weight.map(|weight| ShaperInstance::from_variations(&font, [(Tag::new(b"wght"), weight)]));
        let shaper = data.shaper(&font).instance(instance.as_ref()).build();
        let kerning_off = [Feature::new(Tag::new(b"kern"), 0, ..)];
        let first = laying.glyphs.len();
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(line.get(run.clone())?);
        buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        if let Some(language) = language.and_then(|tag| tag.parse().ok()) {
            buffer.set_language(language);
        }
        buffer.guess_segment_properties();
        let shaped = shaper.shape(buffer, ShapeOptions::new().features(&kerning_off));
        for (glyph, place) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let advance = self.room(f64::from(place.x_advance), k);
            laying.glyphs.push(Glyph {
                id: ttf_parser::GlyphId(u16::try_from(glyph.glyph_id).ok()?),
                x: laying.pen + f64::from(place.x_offset) * k,
                advance,
                rise: f64::from(place.y_offset) * k,
                // The buffer numbers its clusters by their bytes in the run.
                cluster: run.start + usize::try_from(glyph.cluster).ok()?,
            });
            laying.pen += advance;
            laying.gap = 0.0;
            if advance != 0.0 {
                laying.pen += self.letter_spacing;
                laying.gap = self.letter_spacing;
            }
        }
        laying.runs.push(Run { glyphs: first..laying.glyphs.len(), text: run, rtl, face, shaped: true });
        Some(())
    }

    /// The bytes `run` of `line` by the rule of a line that isn't shaped ([`Self::glyphs`]), as run `face` of `laying`.
    pub(crate) fn plain_run(&self, line: &str, run: Range<usize>, k: f64, face: usize, laying: &mut Laying) -> Option<()> {
        let first = laying.glyphs.len();
        let start = laying.pen;
        for glyph in self.glyphs(line.get(run.clone())?, k) {
            laying.pen = start + glyph.x + glyph.advance + self.letter_spacing;
            laying.gap = self.letter_spacing;
            laying.glyphs.push(Glyph { x: start + glyph.x, cluster: run.start + glyph.cluster, ..glyph });
        }
        laying.runs.push(Run { glyphs: first..laying.glyphs.len(), text: run, rtl: false, face, shaped: false });
        Some(())
    }
}

/// Outline geometry of `text` in the built-in font (see [`text_geometry_in`]).
pub fn text_geometry(text: &str, at: Vec2, height: f64, angle: f64) -> Result<Vec<LinkGeom>> {
    text_geometry_in(None, text, at, height, angle)
}

/// Why laying a line across primary and fallback faces failed.
pub(crate) enum MixedLineError {
    Missing(Vec<char>),
    Unshapable,
}

/// Lay out `line` across `faces` (0 is the text's own, `1..` are fallbacks) with `scales` and optional `language`.
/// When `require_all` is true, any character lacking a glyph in `faces`/`found` returns `MixedLineError::Missing`;
/// otherwise it stays on face 0.
pub(crate) fn mixed_line(
    line: &str,
    faces: &[&TextMetrics],
    found: &HashMap<char, usize>,
    scales: &[f64],
    language: Option<&str>,
    require_all: bool,
) -> std::result::Result<LaidLine, MixedLineError> {
    let spans = font_spans(line, faces, found, require_all).map_err(MixedLineError::Missing)?;
    let info = crate::quantities::in_order(line, None, faces.first().is_some_and(|metrics| metrics.on_paper));
    let mut laying = Laying::default();
    for paragraph in &info.paragraphs {
        let (levels, level_runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for level_run in level_runs {
            let rtl = levels.get(level_run.start).is_some_and(|level| level.is_rtl());
            let cut = |(span, face): &(Range<usize>, usize)| {
                let (start, end) = (span.start.max(level_run.start), span.end.min(level_run.end));
                (start < end).then_some((start..end, *face))
            };
            let mut pieces: Vec<(Range<usize>, usize)> = spans.iter().filter_map(cut).collect();
            if rtl {
                pieces.reverse();
            }
            for (piece, face) in pieces {
                let (metrics, k) = (*faces.get(face).ok_or(MixedLineError::Unshapable)?, *scales.get(face).ok_or(MixedLineError::Unshapable)?);
                let complex = line.get(piece.clone()).is_some_and(|s| s.chars().any(is_complex_script));
                let set = match (face, rtl, complex) {
                    (0, false, false) => metrics.plain_run(line, piece, k, face, &mut laying),
                    (0, true, _) => metrics.shape_run(line, piece, true, None, k, face, &mut laying),
                    (_, false, true) => {
                        let Some(piece_str) = line.get(piece.clone()) else {
                            return Err(MixedLineError::Unshapable);
                        };
                        let mut ok = Some(());
                        for sub in split_script_runs(piece_str, piece.start) {
                            let sub_complex = line.get(sub.clone()).is_some_and(|s| s.chars().any(is_complex_script));
                            ok = if face != 0 || sub_complex {
                                metrics.shape_run(line, sub, false, language, k, face, &mut laying)
                            } else {
                                metrics.plain_run(line, sub, k, face, &mut laying)
                            };
                            if ok.is_none() {
                                break;
                            }
                        }
                        ok
                    }
                    _ => metrics.shape_run(line, piece, rtl, language, k, face, &mut laying),
                };
                set.ok_or(MixedLineError::Unshapable)?;
            }
        }
    }
    Ok(laying.line())
}

/// Which font sets each stretch of `line`, in the line's order, or the characters no font has when `require_all` is true.
fn font_spans(
    line: &str,
    faces: &[&TextMetrics],
    found: &HashMap<char, usize>,
    require_all: bool,
) -> std::result::Result<Vec<(Range<usize>, usize)>, Vec<char>> {
    use unicode_bidi::BidiClass::{AL, BN, L, NSM, R};
    let has = |face: usize, ch: char| faces.get(face).is_some_and(|metrics| metrics.missing(ch.encode_utf8(&mut [0; 4])).is_empty());
    let own = |ch: char| if has(0, ch) { Some(0) } else { found.get(&ch).copied() };
    let (mut spans, mut missing): (Vec<(Range<usize>, usize)>, Vec<char>) = (Vec::new(), Vec::new());
    // On paper, a space, a digit or a mark stays in another font only after a letter in it, not
    // after a lone symbol the text's font lacks (`⌴`, `↧`, #42133). A sketch's text keeps the
    // outlines it had.
    let mut after_letter = !require_all;
    for (at, ch) in line.char_indices() {
        let current = spans.last().map(|(_, face)| *face);
        let face = match unicode_bidi::bidi_class(ch) {
            L | R | AL => own(ch),
            NSM => match current {
                None => own(ch),
                Some(face) if has(face, ch) => Some(face),
                // In sketch text, if the current primary face has the base letter but lacks a
                // combining mark, move the whole combining sequence to a fallback that covers it.
                Some(0) if !require_all => {
                    let fb = found.get(&ch).copied().filter(|&f| has(f, ch));
                    if let Some(fb) = fb
                        && let Some((last_span, last_face)) = spans.last_mut()
                        && *last_face == 0
                        && let Some(seq) = line.get(last_span.clone())
                        && let Some((base_rel, _)) = seq.char_indices().rev().find(|(_, c)| unicode_bidi::bidi_class(*c) != NSM)
                    {
                        let seq_start = last_span.start + base_rel;
                        if line.get(seq_start..last_span.end).is_some_and(|s| s.chars().all(|c| has(fb, c))) {
                            let end = last_span.end;
                            if seq_start > last_span.start {
                                last_span.end = seq_start;
                                spans.push((seq_start..end, fb));
                            } else {
                                *last_face = fb;
                            }
                            Some(fb)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                Some(_) => None,
            },
            BN => current.filter(|face| *face != 0 || has(0, ch)).or_else(|| own(ch)),
            _ => current.filter(|face| (*face == 0 || after_letter) && has(*face, ch)).or_else(|| own(ch)),
        };
        let face = match face {
            Some(face) => face,
            None if !require_all => 0,
            None => {
                missing.push(ch);
                continue;
            }
        };
        if require_all {
            after_letter = matches!(unicode_bidi::bidi_class(ch), L | R | AL) || after_letter && current == Some(face);
        }
        match spans.last_mut() {
            Some((span, last)) if *last == face && span.end == at => span.end = at + ch.len_utf8(),
            _ => spans.push((at..at + ch.len_utf8(), face)),
        }
    }
    if missing.is_empty() { Ok(spans) } else { Err(missing) }
}

/// Outline geometry of `text` in `font` (None: the built-in font; else a font file path or an
/// installed family name, see [`crate::fonts::font_data`]) with its baseline starting at `at`,
/// capital height `height` (mm), rotated by `angle` (radians) about `at`. Lines break at `\n`.
pub fn text_geometry_in(font: Option<&str>, text: &str, at: Vec2, height: f64, angle: f64) -> Result<Vec<LinkGeom>> {
    text_geometry_styled(font, text, at, height, angle, &TextStyle::default(), None)
}

/// Outline geometry of `text` set in `style` (see [`text_geometry_in`]). With `path` (the
/// points of the curve [`TextStyle::path`] names) the baseline follows it: each letter stands on
/// the curve, turned with it, and the lines after the first run below it.
pub fn text_geometry_styled(
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<Vec<LinkGeom>> {
    text_geometry_styled_in(&font_dirs(), font, text, at, height, angle, style, path)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn text_geometry_styled_in(
    dirs: &[PathBuf],
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<Vec<LinkGeom>> {
    let (geom, _) = text_geometry_styled_with_missing_in(dirs, font, text, at, height, angle, style, path)?;
    Ok(geom)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn text_geometry_styled_with_missing(
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, Vec<char>)> {
    text_geometry_styled_with_missing_in(&font_dirs(), font, text, at, height, angle, style, path)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn text_geometry_styled_with_missing_in(
    dirs: &[PathBuf],
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, Vec<char>)> {
    check_text(text, at, height, angle, style)?;
    let (data, slant) = font_data_styled(font, style.bold, style.italic)?;
    let (geom, _, _, missing) = lay_text_with_missing_in(dirs, &data, slant, text, at, height, angle, style, path)?;
    Ok((geom, missing))
}

/// Outlines and diagnostics for a saved sketch text.
#[derive(Debug)]
pub struct SavedTextGeometry {
    pub geom: Vec<LinkGeom>,
    pub note: Option<SavedFontNote>,
    pub missing: Vec<char>,
    /// True when `font_data_saved` fell back to the built-in font (`data.path().is_none()`),
    /// false when the requested font's own face was used.
    pub used_builtin: bool,
    /// Whether bold was made up for the font, or for a sign it borrows: another computer, or an
    /// earlier version, may have set the saved outlines in a bold face or in a regular one.
    pub heavier: bool,
}

/// [`text_geometry_styled`] for a text saved in a design: when this computer lacks its font,
/// it is set in what is here instead, with a note saying so ([`font_data_saved`],
/// #19230).
pub fn saved_text_geometry(
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, Option<SavedFontNote>)> {
    saved_text_geometry_in(&font_dirs(), font, text, at, height, angle, style, path)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn saved_text_geometry_in(
    dirs: &[PathBuf],
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, Option<SavedFontNote>)> {
    let out = saved_text_geometry_with_missing_in(dirs, font, text, at, height, angle, style, path)?;
    Ok((out.geom, out.note))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn saved_text_geometry_with_missing(
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<SavedTextGeometry> {
    saved_text_geometry_with_missing_in(&font_dirs(), font, text, at, height, angle, style, path)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn saved_text_geometry_with_missing_in(
    dirs: &[PathBuf],
    font: Option<&str>,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<SavedTextGeometry> {
    check_text(text, at, height, angle, style)?;
    let ((data, slant), mut note) = font_data_saved(font, style.bold, style.italic)?;
    let used_builtin = data.path().is_none();
    let heavier = data.heavier || (style.bold && TextMetrics::new(&data, style)?.borrows_diameter(text));
    let (geom, unresolved_complex, used_fallback, missing) = lay_text_with_missing_in(dirs, &data, slant, text, at, height, angle, style, path)?;
    if note.is_none() && (unresolved_complex || used_fallback) {
        note = Some(if unresolved_complex {
            SavedFontNote {
                reason: "the font lacks glyphs for this script and no fallback font is installed here".into(),
                substitution: "the text keeps its saved outlines until a matching font is installed".into(),
            }
        } else {
            SavedFontNote {
                reason: "the font lacks glyphs for this script and used a system fallback font".into(),
                substitution: "the text keeps its saved outlines so another computer does not reshape it with a different fallback font".into(),
            }
        });
    }
    Ok(SavedTextGeometry { geom, note, missing, used_builtin, heavier })
}

/// Formats a warning for characters missing from `font` (or [`DEFAULT_FONT_FAMILY`] when `font` is
/// `None` or blank). Returns `None` when `missing` is empty.
pub fn missing_glyph_warning(font: Option<&str>, missing: &[char]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let font_name = font.map(str::trim).filter(|f| !f.is_empty()).unwrap_or(DEFAULT_FONT_FAMILY);
    let chars = missing.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>().join(", ");
    Some(format!("the font {font_name} has no glyph for {chars}; missing glyphs render as '?' or placeholder"))
}

/// What fallback fonts (if any) sketch text uses for missing complex-script characters in `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SketchTextFontNote {
    pub fallback_families: Vec<String>,
    pub missing_scripts: Vec<&'static str>,
}

/// Inspects whether `font` covers the complex-script characters of `text`, and which fallback
/// families or missing scripts apply. Returns `None` when `font` already covers all complex-script
/// characters (or when the font itself cannot be loaded).
pub fn sketch_text_font_note(font: Option<&str>, text: &str, bold: bool, italic: bool) -> Option<SketchTextFontNote> {
    sketch_text_font_note_in(&font_dirs(), font, text, bold, italic)
}

pub(crate) fn sketch_text_font_note_in(dirs: &[PathBuf], font: Option<&str>, text: &str, bold: bool, italic: bool) -> Option<SketchTextFontNote> {
    if !text.chars().any(is_complex_script) {
        return None;
    }
    let style = TextStyle { bold, italic, ..TextStyle::default() };
    let (data, _) = font_data_styled(font, bold, italic).ok()?;
    let metrics = TextMetrics::new(&data, &style).ok()?;
    let lacking: BTreeSet<char> = text.split('\n').flat_map(|line| metrics.missing(line)).filter(|ch| is_complex_script(*ch)).collect();
    if lacking.is_empty() {
        return None;
    }
    let queries: Vec<Query> = lacking.iter().map(|ch| Query::new(dirs, Han::SimplifiedChinese, bold, italic, *ch)).collect();
    let answers = fallback::answers(&queries, true).unwrap_or_else(|| vec![None; queries.len()]);
    let mut fallback_families = Vec::new();
    let mut missing_scripts = Vec::new();
    for (ch, answer) in lacking.iter().zip(answers) {
        if let Some((path, index)) = answer
            && let Some(face_data) = face_at(&path, index)
        {
            if let Some(name) = face_family(&face_data)
                && !fallback_families.contains(&name)
            {
                fallback_families.push(name);
            }
            continue;
        }
        let script = match fallback::script_name(*ch, Han::SimplifiedChinese).0 {
            "Other text" => "Complex script",
            name => name,
        };
        if !missing_scripts.contains(&script) {
            missing_scripts.push(script);
        }
    }
    Some(SketchTextFontNote { fallback_families, missing_scripts })
}

/// Most characters [`sketch_text_missing_characters`] names, and looks for a font for: a text can lack a whole script.
const MAX_NAMED_CHARACTERS: usize = 8;

/// The characters of a sketch text its font lacks and no other font stands in for (the text's outlines have a `?` or the
/// font's box there), and the installed fonts that have them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingCharacters {
    /// Each once, in order of first appearance: the first few of them.
    pub characters: Vec<char>,
    /// The text lacks others too.
    pub more: bool,
    /// Fonts that have them, as the font of a text names one: a family, or a file when the family's face in the text's
    /// style lacks what another face of it has. Each comes with those of `characters` it is named for: a character has
    /// one font, or none when no installed font has it. None while the fonts are still being searched.
    pub fonts: Option<FontsFound>,
}

/// The fonts a search found: each one's name and the characters it is named for.
pub(crate) type FontsFound = Vec<(String, Vec<char>)>;

/// What a search for fonts is asked: the font folders, whose Han the text wants, bold, italic and the characters.
pub(crate) type FontsWanted = (Vec<PathBuf>, Han, bool, bool, Vec<char>);

/// Most answers of [`fonts_with`] kept; past it the table starts again.
const MAX_FONTS_FOUND: usize = 64;

#[derive(Default)]
struct FontsSearch {
    found: HashMap<FontsWanted, FontsFound>,
    /// One search at a time: words typed meanwhile are searched for when it is done.
    running: bool,
}

fn fonts_search() -> MutexGuard<'static, FontsSearch> {
    static STATE: OnceLock<Mutex<FontsSearch>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The installed fonts that have the characters of `wanted`, or None until a thread has searched for them. When no
/// thread can be started the next call tries again: the caller, a window drawing a frame, never searches itself.
fn fonts_with(wanted: FontsWanted) -> Option<FontsFound> {
    let mut state = fonts_search();
    if let Some(found) = state.found.get(&wanted) {
        return Some(found.clone());
    }
    if !state.running {
        // The thread waits for this lock before it says it is done.
        let spawned = std::thread::Builder::new().name("font-names".into()).spawn(move || {
            // A search that panics has found no font: the next one can start, and the window stops asking for this one.
            let found = std::panic::catch_unwind(|| search_fonts_with(&wanted)).unwrap_or_default();
            let mut state = fonts_search();
            if state.found.len() >= MAX_FONTS_FOUND {
                state.found.clear();
            }
            state.found.insert(wanted, found);
            state.running = false;
        });
        state.running = spawned.is_ok();
    }
    None
}

pub(crate) fn search_fonts_with((dirs, han, bold, italic, characters): &FontsWanted) -> FontsFound {
    let style = TextStyle { bold: *bold, italic: *italic, ..TextStyle::default() };
    let queries: Vec<Query> = characters.iter().map(|ch| Query::new(dirs, *han, *bold, *italic, *ch)).collect();
    let answers = fallback::answers(&queries, true).unwrap_or_default();
    let has = |data: &FontData, ch: char| TextMetrics::new(data, &style).is_ok_and(|metrics| !metrics.is_missing(ch));
    let mut left = characters.clone();
    let mut fonts = FontsFound::new();
    for (ch, answer) in characters.iter().zip(answers) {
        // A font named for an earlier character is named for all it has, so few fonts are named.
        if !left.contains(ch) {
            continue;
        }
        let Some((path, index)) = answer else { continue };
        let Some(face) = face_at(&path, index) else { continue };
        // The family as choosing it sets the text: in its face nearest the style, which isn't always the face found. The
        // built-in font's name means the built-in font, and a name with a dot first is a system's private font.
        let family = face_family(&face)
            .filter(|name| !name.starts_with('.') && check_family(name).is_ok() && normalize(name) != normalize(DEFAULT_FONT_FAMILY))
            .and_then(|name| {
                let (mut chosen, face_bold, _) = find_style_in(dirs, &name, *bold, *italic).ok()??;
                if *bold && !face_bold && variable_bold(&chosen).is_none() {
                    // Edit Text turns Bold off for a family without it, which can set the text in another of its faces.
                    (chosen, _, _) = find_style_in(dirs, &name, false, *italic).ok()??;
                }
                has(&chosen, *ch).then_some((name, chosen))
            });
        // A file is set in its first face.
        let Some((name, data)) = family.or_else(|| (index == 0).then(|| (path.display().to_string(), face))) else { continue };
        let (named, lacks): (Vec<char>, Vec<char>) = left.iter().copied().partition(|ch| has(&data, *ch));
        if !named.is_empty() {
            left = lacks;
            fonts.push((name, named));
        }
    }
    fonts
}

/// What [`MissingCharacters`] says of `text` in `font`; None when the font has every character (or can't be loaded).
/// Complex scripts are left to [`sketch_text_font_note`], and characters that print nothing are not named. It never
/// waits for the search for fonts, which has a thread of its own: ask again until `fonts` is there.
pub fn sketch_text_missing_characters(font: Option<&str>, text: &str, bold: bool, italic: bool) -> Option<MissingCharacters> {
    sketch_text_missing_characters_in(&font_dirs(), font, text, bold, italic)
}

pub(crate) fn sketch_text_missing_characters_in(
    dirs: &[PathBuf],
    font: Option<&str>,
    text: &str,
    bold: bool,
    italic: bool,
) -> Option<MissingCharacters> {
    let style = TextStyle { bold, italic, ..TextStyle::default() };
    let (data, _) = font_data_styled(font, bold, italic).ok()?;
    let metrics = TextMetrics::new(&data, &style).ok()?;
    let text = clean_text(text);
    let mut seen = HashSet::new();
    let mut characters: Vec<char> = text
        .split('\n')
        .flat_map(|line| metrics.missing(line))
        .filter(|ch| !is_complex_script(*ch) && !ch.is_control() && !is_harfrust_default_ignorable(*ch) && seen.insert(*ch))
        .collect();
    if characters.is_empty() {
        return None;
    }
    let more = characters.len() > MAX_NAMED_CHARACTERS;
    characters.truncate(MAX_NAMED_CHARACTERS);
    if dirs.is_empty() {
        // The browser has no installed fonts to name, and asking would fetch the web app's.
        return Some(MissingCharacters { characters, more, fonts: Some(Vec::new()) });
    }
    let han = Han::of("", &text);
    let fonts = fonts_with((dirs.to_vec(), han, bold, italic, characters.clone()));
    Some(MissingCharacters { characters, more, fonts })
}

/// The numbers of a text, checked before its font is looked for: finding an installed font can
/// mean reading its folders.
fn check_text(text: &str, at: Vec2, height: f64, angle: f64, style: &TextStyle) -> Result<()> {
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(SketchError::TooLarge);
    }
    check_height(height)?;
    if !(angle.is_finite() && at.is_finite()) {
        return Err(SketchError::Invalid("the text's place and angle must be finite".into()));
    }
    if !valid_box_width(style.width) {
        return Err(SketchError::Invalid(format!("the text's width must be between 0 (no box) and {MAX_BOX_WIDTH} mm")));
    }
    check_spacing(style)
}

/// A width (mm) a text's box can have; 0 is no box.
fn valid_box_width(width: f64) -> bool {
    (0.0..=MAX_BOX_WIDTH).contains(&width)
}

/// `width` times `scale` as a box's width: `None` where that is too large. A captured width times
/// the length it was captured against can come out a rounding above the most a box can have.
pub(crate) fn scaled_box_width(width: f64, scale: f64) -> Option<f64> {
    let scaled = width * scale;
    let most = MAX_BOX_WIDTH * (1.0 + BOX_ROUNDING);
    (0.0..=most).contains(&scaled).then(|| scaled.min(MAX_BOX_WIDTH))
}

/// `line` broken between words so that each row holds as many of them as fit in `width`, by what
/// `measure` says a row takes. A word is never cut: one wider than the box stands on a row of its
/// own and sticks out. The spaces at a break go; all others stay. With `shrinks`, a longer row can
/// be the narrower one (letters set closer than some are wide), so each word is asked on its own too.
fn rows_in_box(line: &str, width: f64, shrinks: bool, mut measure: impl FnMut(&str) -> Result<f64>) -> Result<Vec<&str>> {
    let most = width * (1.0 + BOX_ROUNDING);
    let mut rows = Vec::new();
    let mut rest = line.trim_end_matches(' ');
    while shrinks || measure(rest)? > most {
        // Where a row could end: at the first space after a word, or with the line.
        let mut after_word = false;
        let (mut word, mut end) = (0, None);
        for (at, ch) in rest.char_indices().chain([(rest.len(), ' ')]) {
            if ch != ' ' && !after_word {
                word = at;
            }
            if ch == ' ' && after_word {
                let too_wide = measure(rest.get(..at).unwrap_or(rest))? > most;
                if too_wide || shrinks && measure(rest.get(word..at).unwrap_or(rest))? > most {
                    end = end.or(Some(at));
                    break;
                }
                end = Some(at);
            }
            after_word = ch != ' ';
        }
        let Some((row, next)) = end.and_then(|at| rest.split_at_checked(at)).filter(|(_, next)| !next.is_empty()) else { break };
        rows.push(row);
        rest = next.trim_start_matches(' ');
    }
    rows.push(rest);
    Ok(rows)
}

/// Resolve installed fallback faces for `lacking` characters in `dirs`, applying nearest bold/italic style.
fn sketch_fallback_faces(dirs: &[PathBuf], lacking: &BTreeSet<char>, style: &TextStyle) -> (Vec<FontData>, HashMap<char, usize>) {
    let (mut others, mut found) = (Vec::new(), HashMap::new());
    if lacking.is_empty() {
        return (others, found);
    }
    let queries: Vec<Query> = lacking.iter().map(|ch| Query::new(dirs, Han::SimplifiedChinese, style.bold, style.italic, *ch)).collect();
    let Some(answers) = fallback::answers(&queries, true) else {
        return (others, found);
    };
    let mut places: HashMap<(PathBuf, u32), usize> = HashMap::new();
    for (ch, answer) in lacking.iter().zip(answers) {
        let Some(key) = answer else { continue };
        let place = match places.get(&key) {
            Some(place) => *place,
            None => {
                let Some(mut face_data) = face_at(&key.0, key.1) else { continue };
                if style.bold && ttf_parser::Face::parse(face_data.bytes(), face_data.index).is_ok_and(|f| !crate::fonts::marks_bold(&f)) {
                    face_data.embolden();
                }
                if TextMetrics::new(&face_data, style).is_err() {
                    continue;
                }
                others.push(face_data);
                places.insert(key, others.len());
                others.len()
            }
        };
        found.insert(*ch, place);
    }
    (others, found)
}

/// The outlines of `text` set in the face `data` (`slant`: slanted, as the font has no italic),
/// falling back per run for missing complex-script characters in `dirs`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn lay_text_in(
    dirs: &[PathBuf],
    data: &FontData,
    slant: bool,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, bool, bool)> {
    let (out, unresolved_complex, used_fallback, _) = lay_text_with_missing_in(dirs, data, slant, text, at, height, angle, style, path)?;
    Ok((out, unresolved_complex, used_fallback))
}

/// [`lay_text_in`] together with unique characters in `text` that lack a glyph in `data` and
/// were not placed on a fallback face (`face != 0`), in order of first appearance.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lay_text_with_missing_in(
    dirs: &[PathBuf],
    data: &FontData,
    slant: bool,
    text: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
    path: Option<&[Vec2]>,
) -> Result<(Vec<LinkGeom>, bool, bool, Vec<char>)> {
    let metrics = TextMetrics::new(data, style)?;
    let (k, pitch) = (metrics.scale(height)?, metrics.line_pitch(height)?);
    let lean = SLANT_DEG.to_radians().det_tan();
    let shear = if slant { lean } else { 0.0 };
    let along = path.map(|pts| Path::new(pts, style.reverse)).transpose()?;
    let anchor = along.as_ref().map(|p| p.anchor(style.align)).unwrap_or(0.0);
    let (sin, cos) = angle.det_sin_cos();

    let lacking: BTreeSet<char> = text.split('\n').flat_map(|line| metrics.missing(line)).filter(|ch| is_complex_script(*ch)).collect();
    let (mut other_data, mut found) = sketch_fallback_faces(dirs, &lacking, style);
    // A diameter copied from a dimension or imported from DXF needs the same outline offline.
    // Only installed fallbacks can vary between computers and trigger a saved-font warning.
    let system_faces = other_data.len();
    if metrics.borrows_diameter(text) {
        let mut symbols = crate::fonts::drawing_symbols();
        symbols.heavier = style.bold;
        other_data.push(symbols);
        found.insert('⌀', other_data.len());
    }
    let mut unresolved_complex = lacking.iter().any(|ch| !found.contains_key(ch));
    let other_metrics = other_data.iter().map(|d| TextMetrics::new(d, style)).collect::<Result<Vec<_>>>()?;
    let mut faces = vec![&metrics];
    faces.extend(&other_metrics);
    if !unresolved_complex && !found.is_empty() {
        unresolved_complex = text.split('\n').any(|line| {
            font_spans(line, &faces, &found, false).is_ok_and(|spans| {
                spans.iter().any(|(span, face)| {
                    *face == 0
                        && line
                            .get(span.clone())
                            .is_some_and(|s| s.chars().any(|ch| is_complex_script(ch) && !metrics.missing(ch.encode_utf8(&mut [0; 4])).is_empty()))
                })
            })
        });
    }
    let own_em = f64::from(metrics.units_per_em());
    let scales: Vec<f64> = faces.iter().map(|f| k * own_em / f64::from(f.units_per_em())).collect();
    let shears: Vec<f64> =
        std::iter::once(shear).chain(other_metrics.iter().map(|f| if style.italic && !f.is_italic() { lean } else { 0.0 })).collect();

    let lay = |line: &str| {
        if found.is_empty() {
            Ok(metrics.laid_out(line, k))
        } else {
            mixed_line(line, &faces, &found, &scales, None, false).map_err(|_| SketchError::Invalid("a run of text the font can't shape".into()))
        }
    };
    let boxed = style.width > 0.0 && along.is_none();
    let mut rows = Vec::new();
    for line in text.split('\n') {
        if boxed {
            rows.extend(rows_in_box(line, style.width, style.letter_spacing < 0.0, |row| Ok(lay(row)?.width))?);
        } else {
            rows.push(line);
        }
    }
    let lift = style.vertical_align.shift(rows.len(), height, pitch, metrics.descent(height)?);

    let mut out = Vec::new();
    // The heavier glyphs worked out so far, by face, glyph and whether they stand on a letter: the same letters come again.
    let mut heavy: HashMap<(usize, u16, bool), Vec<Vec<Seg2>>> = HashMap::new();
    let mut used_fallback = false;
    let mut missing = Vec::new();
    let mut seen_missing = HashSet::new();
    for (row, line) in rows.into_iter().enumerate() {
        let base_y = lift - (row as f64) * pitch;
        let laid = lay(line)?;
        let start = style.align.start(laid.width) + if boxed { style.align.inside(style.width) } else { 0.0 };
        let mut line_missing: Vec<(usize, char)> = Vec::new();
        for run in &laid.runs {
            if run.face != 0 && run.face <= system_faces {
                used_fallback = true;
            }
            let (face_metrics, face_scale, face_shear) = (faces[run.face], scales[run.face], shears[run.face]);
            let Some(glyphs) = laid.glyphs.get(run.glyphs.clone()) else { continue };
            if run.face == 0 {
                if !run.shaped {
                    if let Some(slice) = line.get(run.text.clone()) {
                        for (rel, ch) in slice.char_indices() {
                            if metrics.is_missing(ch) {
                                line_missing.push((run.text.start + rel, ch));
                            }
                        }
                    }
                } else {
                    let mut starts: Vec<usize> = glyphs.iter().map(|g| g.cluster).collect();
                    starts.sort_unstable();
                    starts.dedup();
                    for g in glyphs {
                        if g.id.0 != 0 {
                            continue;
                        }
                        let cluster_start = g.cluster.max(run.text.start);
                        let cluster_end = starts.get(starts.partition_point(|&s| s <= g.cluster)).copied().unwrap_or(run.text.end).min(run.text.end);
                        if cluster_start < cluster_end
                            && let Some(slice) = line.get(cluster_start..cluster_end)
                        {
                            for (rel, ch) in slice.char_indices() {
                                if !is_harfrust_default_ignorable(ch) && metrics.is_missing(ch) {
                                    line_missing.push((cluster_start + rel, ch));
                                }
                            }
                        }
                    }
                }
            }
            for &Glyph { id: gid, x, advance, rise, .. } in glyphs {
                // The glyph's frame: its origin on the baseline and the way the baseline runs.
                let (origin, dir) = match &along {
                    None => {
                        let dir = Vec2::new(cos, sin);
                        (at + dir * (start + x) + Vec2::new(-sin, cos) * base_y, dir)
                    }
                    Some(p) => {
                        let (mid, dir) = p.frame(anchor + start + x + advance / 2.0, advance);
                        (mid - dir * (advance / 2.0) + Vec2::new(-dir.y, dir.x) * base_y, dir)
                    }
                };
                let up = Vec2::new(-dir.y, dir.x);
                let noise = height * GLYPH_NOISE_FRACTION;
                let outline = |origin: Vec2, dir: Vec2, up: Vec2, rise: f64| {
                    let map = Box::new(move |gx: f32, gy: f32| {
                        let (gx, gy) = (f64::from(gx) * face_scale, f64::from(gy) * face_scale);
                        origin + dir * (gx + gy * face_shear) + up * (gy + rise)
                    });
                    let mut ob = Outline { replacements: Vec::new(), loops: Vec::new(), start: origin, cur: origin, noise, map };
                    let _ = face_metrics.face.outline_glyph(gid, &mut ob);
                    ob.finish();
                    ob.loops
                };
                // Asked of the glyph upright at the sketch's origin and cut there, then set in its
                // place, so every copy of a letter is cut alike, whatever way it faces, and the
                // answer is worked out once.
                let mut upright = outline(Vec2::ZERO, Vec2::X, Vec2::new(0.0, 1.0), 0.0);
                let by = face_metrics.heavier * face_scale;
                if by > 0.0 {
                    // The pen moved on past the wider letter before a mark that stands on it.
                    let after_letter = advance == 0.0 && !run.rtl;
                    let made = heavy.entry((run.face, gid.0, after_letter));
                    upright = made.or_insert_with(|| heavier_letter(&upright, by, face_metrics.cap * face_scale, after_letter)).clone();
                }
                let place = Rigid2::along_unit(dir, origin + up * rise);
                let placed = |loops: &[Vec<Seg2>]| loops.iter().map(|contour| contour.iter().map(|s| place.seg(s)).collect()).collect();
                let cut = text_corners::corner_for(&upright, noise, height)?.and_then(|how| text_corners::cut(&upright, noise, how));
                let loops: Vec<Vec<Seg2>> = match cut {
                    Some(cut) => placed(&cut),
                    None if by > 0.0 => placed(&upright),
                    None => outline(origin, dir, up, rise),
                };
                out.extend(loops.iter().flatten().filter_map(LinkGeom::from_seg));
                // A font can give a glyph any number of points: stop where the link would be refused anyway.
                if out.len() > MAX_LINK_ENTITIES {
                    return Err(SketchError::TooLarge);
                }
            }
        }
        line_missing.sort_by_key(|(pos, _)| *pos);
        for (_, ch) in line_missing {
            if seen_missing.insert(ch) {
                missing.push(ch);
            }
        }
    }
    if out.iter().any(|g| !geom_finite(g)) {
        return Err(SketchError::Invalid("the text does not fit its path".into()));
    }
    Ok((out, unresolved_complex, used_fallback, missing))
}

/// The outline `loops` of a glyph standing on y = 0 with every side moved out `by`, its capitals still `cap` high and
/// its left edge where it was; a mark set `after_letter` stays over that letter's middle instead. A glyph too fine to
/// be made heavier stays as it is.
fn heavier_letter(loops: &[Vec<Seg2>], by: f64, cap: f64, after_letter: bool) -> Vec<Vec<Seg2>> {
    let shift = if after_letter { -by } else { by };
    cad_geom::heavier_glyph::heavier_glyph(loops, by, cap, shift).unwrap_or_else(|| loops.to_vec())
}

/// Default-ignorable codepoints hidden by HarfRust during shaping (`ot_shape::hide_default_ignorables`).
fn is_harfrust_default_ignorable(ch: char) -> bool {
    let code = u32::from(ch);
    let plane = code >> 16;
    if plane == 0 {
        match code >> 8 {
            0x00 => code == 0x00AD,
            0x03 => code == 0x034F,
            0x06 => code == 0x061C,
            0x17 => (0x17B4..=0x17B5).contains(&code),
            0x18 => (0x180B..=0x180E).contains(&code),
            0x20 => (0x200B..=0x200F).contains(&code) || (0x202A..=0x202E).contains(&code) || (0x2060..=0x206F).contains(&code),
            0xFE => (0xFE00..=0xFE0F).contains(&code) || code == 0xFEFF,
            0xFF => (0xFFF0..=0xFFF8).contains(&code),
            _ => false,
        }
    } else {
        match plane {
            0x01 => (0x1D173..=0x1D17A).contains(&code),
            0x0E => (0xE0000..=0xE0FFF).contains(&code),
            _ => false,
        }
    }
}

fn geom_finite(g: &LinkGeom) -> bool {
    match g {
        LinkGeom::Line(a, b) => a.is_finite() && b.is_finite(),
        LinkGeom::Conic { a, apex, b, rho } => a.is_finite() && apex.is_finite() && b.is_finite() && rho.is_finite(),
        LinkGeom::Spline { pts, .. } => pts.iter().all(|p| p.is_finite()),
        _ => true,
    }
}

/// A curve a text follows, as points with the distance along it to each: oriented so the text
/// reads left to right (an open curve runs rightwards, a closed one clockwise, the text on its
/// outside) unless reversed.
struct Path {
    pts: Vec<Vec2>,
    along: Vec<f64>,
    closed: bool,
}

/// The open path's end-to-end direction determines which way the text runs.
/// Use the same tolerance for laying it out and for turning its group.
struct OpenPath {
    first: Vec2,
    last: Vec2,
    length: f64,
}

impl OpenPath {
    fn reads_forward(&self) -> bool {
        self.last.x >= self.first.x - 1e-9 * self.length
    }
}

impl Path {
    fn prepare(points: &[Vec2]) -> Result<(Vec<Vec2>, Option<OpenPath>)> {
        let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
        for p in points {
            if !p.is_finite() {
                return Err(SketchError::Invalid("the text's path is not a finite curve".into()));
            }
            if pts.last().is_none_or(|q: &Vec2| q.dist(*p) > 1e-9) {
                pts.push(*p);
            }
        }
        let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) else {
            return Err(SketchError::Invalid("the text's path has no length".into()));
        };
        let length: f64 = pts.iter().zip(pts.iter().skip(1)).map(|(a, b)| a.dist(*b)).sum();
        if pts.len() < 2 || length < 1e-9 {
            return Err(SketchError::Invalid("the text's path has no length".into()));
        }
        let closed = first.dist(last) <= 1e-9 * length.max(1.0);
        Ok((pts, (!closed).then_some(OpenPath { first, last, length })))
    }

    fn new(points: &[Vec2], reverse: bool) -> Result<Path> {
        let (mut pts, open) = Self::prepare(points)?;
        let closed = open.is_none();
        let readable = if let Some(path) = open {
            path.reads_forward()
        } else {
            // Clockwise: the text stands on the outside.
            Ring::from(pts.clone()).signed_area() <= 0.0
        };
        if readable == reverse {
            pts.reverse();
        }
        let mut along = Vec::with_capacity(pts.len());
        let mut total = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)) {
                total += prev.dist(*p);
            }
            along.push(total);
        }
        Ok(Path { pts, along, closed })
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// Where the lines are aligned to: an open curve's start, middle or end; on a closed curve
    /// its top, whatever the alignment.
    fn anchor(&self, align: TextAlign) -> f64 {
        if self.closed {
            return self.pts.iter().zip(&self.along).max_by(|(p, _), (q, _)| p.y.total_cmp(&q.y)).map(|(_, s)| *s).unwrap_or(0.0);
        }
        match align {
            TextAlign::Left => 0.0,
            TextAlign::Center => self.length() / 2.0,
            TextAlign::Right => self.length(),
        }
    }

    /// The point at distance `s` along the curve (around a closed one; past the ends of an open
    /// one, straight on).
    fn point(&self, s: f64) -> Vec2 {
        let length = self.length();
        let s = if self.closed { s.rem_euclid(length) } else { s };
        let (first, last) = (self.pts.first().copied().unwrap_or_default(), self.pts.last().copied().unwrap_or_default());
        if !self.closed && s <= 0.0 {
            let d = self.pts.get(1).and_then(|q| (*q - first).normalized()).unwrap_or(Vec2::X);
            return first + d * s;
        }
        if !self.closed && s >= length {
            let n = self.pts.len();
            let d = n.checked_sub(2).and_then(|i| self.pts.get(i)).and_then(|q| (last - *q).normalized()).unwrap_or(Vec2::X);
            return last + d * (s - length);
        }
        let i = self.along.partition_point(|a| *a < s).clamp(1, self.pts.len().saturating_sub(1).max(1));
        match (self.pts.get(i - 1), self.pts.get(i), self.along.get(i - 1), self.along.get(i)) {
            (Some(a), Some(b), Some(sa), Some(sb)) if sb > sa => *a + (*b - *a) * ((s - sa) / (sb - sa)),
            (Some(a), ..) => *a,
            _ => first,
        }
    }

    /// The point at `s` and the way the curve runs there, over a glyph `width` wide (the chord
    /// across it, so a glyph sits evenly on a bend).
    fn frame(&self, s: f64, width: f64) -> (Vec2, Vec2) {
        let h = (width / 2.0).max(self.length() * 1e-4).max(1e-9);
        let dir = (self.point(s + h) - self.point(s - h)).normalized().unwrap_or(Vec2::X);
        (self.point(s), dir)
    }
}

fn map_link_geom(frame: &Rigid2, g: LinkGeom) -> LinkGeom {
    match g {
        LinkGeom::Point(p) => LinkGeom::Point(frame.point(p)),
        LinkGeom::Line(a, b) => LinkGeom::Line(frame.point(a), frame.point(b)),
        LinkGeom::Circle(c, r) => LinkGeom::Circle(frame.point(c), r),
        LinkGeom::Arc { c, a, b } => LinkGeom::Arc { c: frame.point(c), a: frame.point(a), b: frame.point(b) },
        LinkGeom::Conic { a, apex, b, rho } => LinkGeom::Conic { a: frame.point(a), apex: frame.point(apex), b: frame.point(b), rho },
        LinkGeom::Ellipse { c, major, minor } => LinkGeom::Ellipse { c: frame.point(c), major: frame.point(major), minor },
        LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
            LinkGeom::Spline { pts: pts.into_iter().map(|p| frame.point(p)).collect(), control, degree, periodic, nurbs }
        }
    }
}

fn map_geom_in_frame(mut geom: Vec<LinkGeom>, out_frame: Option<Rigid2>) -> Result<Vec<LinkGeom>> {
    if let Some(frame) = out_frame {
        geom = geom.into_iter().map(|g| map_link_geom(&frame, g)).collect();
        if geom.iter().any(|g| !geom_finite(g)) {
            return Err(SketchError::Invalid("the text does not fit its path".into()));
        }
    }
    Ok(geom)
}

/// The width and height of a text's outlines: along the direction at `angle` (radians) and square
/// to it. `None` for no outlines, and for a curve that no letter is made of.
pub fn text_size(geom: &[LinkGeom], angle: f64) -> Option<Vec2> {
    let segs = geom.iter().map(|g| match g {
        LinkGeom::Line(a, b) => Some(Seg2::Line { a: *a, b: *b }),
        LinkGeom::Conic { a, apex, b, rho } => Some(Seg2::Conic { a: *a, apex: *apex, b: *b, w: rho / (1.0 - rho) }),
        LinkGeom::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None } => {
            let [p0, p1, p2, p3] = <[Vec2; 4]>::try_from(pts.as_slice()).ok()?;
            Some(Seg2::Cubic { p0, p1, p2, p3 })
        }
        _ => None,
    });
    cad_geom::sketch::segs_size(&segs.collect::<Option<Vec<_>>>()?, angle)
}

impl Sketch {
    /// The outline geometry of a text source of this sketch: its path, when it has one, is a
    /// curve of this sketch as it is now.
    pub fn text_source_geometry(&self, src: &LinkSource) -> Result<Vec<LinkGeom>> {
        self.text_source_geometry_with_missing_in_frame(src, None).map(|(geom, _)| geom)
    }

    /// [`Sketch::text_source_geometry`], anchoring closed-path text in `frame` (`(origin, angle)`)
    /// when given.
    pub fn text_source_geometry_in_frame(&self, src: &LinkSource, frame: Option<(Vec2, f64)>) -> Result<Vec<LinkGeom>> {
        let frame = frame
            .filter(|(origin, angle)| origin.is_finite() && angle.is_finite())
            .and_then(|(origin, angle)| Rigid2::onto(Vec2::ZERO, Vec2::X, origin, Vec2::from_angle(angle)));
        self.text_source_geometry_with_missing_in_frame(src, frame).map(|(geom, _)| geom)
    }

    /// [`Sketch::text_source_geometry`] for an existing text link `link_id`, anchoring closed-path
    /// text in its sketch group's own frame when the link belongs to a group.
    pub fn text_source_geometry_for(&self, link_id: &str, src: &LinkSource) -> Result<Vec<LinkGeom>> {
        self.text_source_geometry_with_missing_for(link_id, src).map(|(geom, _)| geom)
    }

    /// [`Sketch::text_source_geometry`] together with unique characters in the text that lack a
    /// glyph in the resolved font (and were not placed on a fallback font), in order of first
    /// appearance.
    pub fn text_source_geometry_with_missing(&self, src: &LinkSource) -> Result<(Vec<LinkGeom>, Vec<char>)> {
        self.text_source_geometry_with_missing_in_frame(src, None)
    }

    /// [`Sketch::text_source_geometry_with_missing`] for an existing text link `link_id`,
    /// anchoring closed-path text in its sketch group's own frame when the link belongs to a
    /// group.
    pub fn text_source_geometry_with_missing_for(&self, link_id: &str, src: &LinkSource) -> Result<(Vec<LinkGeom>, Vec<char>)> {
        self.text_source_geometry_with_missing_in_frame(src, self.text_group_frame(link_id))
    }

    fn text_source_geometry_with_missing_in_frame(&self, src: &LinkSource, frame: Option<Rigid2>) -> Result<(Vec<LinkGeom>, Vec<char>)> {
        let LinkSource::Text { text, at, height, angle, font, style, .. } = src else {
            return Err(SketchError::Invalid("not a text".into()));
        };
        let path = self.text_path_in_frame(style, frame)?;
        let (pts, out_frame) = match path {
            Some((pts, out_frame)) => (Some(pts), out_frame),
            None => (None, None),
        };
        let (geom, missing) = text_geometry_styled_with_missing(font.as_deref(), text, *at, *height, *angle, style, pts.as_deref())?;
        Ok((map_geom_in_frame(geom, out_frame)?, missing))
    }

    /// [`Sketch::text_source_geometry`] for a text saved in the design: set in what this computer
    /// has when it lacks the text's font, with a note saying so ([`saved_text_geometry`], #19230).
    pub fn saved_text_source_geometry(&self, src: &LinkSource) -> Result<(Vec<LinkGeom>, Option<SavedFontNote>)> {
        let out = self.saved_text_source_geometry_with_missing_in_frame(src, None)?;
        Ok((out.geom, out.note))
    }

    /// [`Sketch::saved_text_source_geometry`] for an existing text link `link_id`, anchoring
    /// closed-path text in its sketch group's own frame when the link belongs to a group.
    pub fn saved_text_source_geometry_for(&self, link_id: &str, src: &LinkSource) -> Result<(Vec<LinkGeom>, Option<SavedFontNote>)> {
        let out = self.saved_text_source_geometry_with_missing_for(link_id, src)?;
        Ok((out.geom, out.note))
    }

    /// [`Sketch::saved_text_source_geometry`] together with missing glyphs and whether the resolved
    /// font fell back to the built-in font.
    pub fn saved_text_source_geometry_with_missing(&self, src: &LinkSource) -> Result<SavedTextGeometry> {
        self.saved_text_source_geometry_with_missing_in_frame(src, None)
    }

    /// [`Sketch::saved_text_source_geometry_with_missing`] for an existing text link `link_id`,
    /// anchoring closed-path text in its sketch group's own frame when the link belongs to a
    /// group.
    pub fn saved_text_source_geometry_with_missing_for(&self, link_id: &str, src: &LinkSource) -> Result<SavedTextGeometry> {
        self.saved_text_source_geometry_with_missing_in_frame(src, self.text_group_frame(link_id))
    }

    fn saved_text_source_geometry_with_missing_in_frame(&self, src: &LinkSource, frame: Option<Rigid2>) -> Result<SavedTextGeometry> {
        let LinkSource::Text { text, at, height, angle, font, style, .. } = src else {
            return Err(SketchError::Invalid("not a text".into()));
        };
        let path = self.text_path_in_frame(style, frame)?;
        let (pts, out_frame) = match path {
            Some((pts, out_frame)) => (Some(pts), out_frame),
            None => (None, None),
        };
        let mut out = saved_text_geometry_with_missing(font.as_deref(), text, *at, *height, *angle, style, pts.as_deref())?;
        out.geom = map_geom_in_frame(out.geom, out_frame)?;
        Ok(out)
    }

    /// Would the usual left-to-right layout swap ends after a group turns?
    /// If so the text's reverse flag must change to keep it on the same end.
    pub fn text_path_swaps_ends(&self, path: &str, turn: f64) -> bool {
        if turn == 0.0 {
            return false;
        }
        let Some(ci) = self.curve_index(path) else { return false };
        let Ok((_, Some(now))) = Path::prepare(&self.polyline(ci)) else { return false };
        // The curve is already in its new pose. Undo just the turn of its chord.
        let previous = Rigid2::turn(-turn).vector(now.last - now.first);
        let before = OpenPath { first: Vec2::ZERO, last: previous, length: now.length };
        now.reads_forward() != before.reads_forward()
    }

    /// The points of the curve a text runs along, if it runs along one. When `frame` is given and
    /// the path is closed, the polyline is expressed in that frame so the closed-path anchor picks
    /// the highest point in the group's own frame, returning the rigid frame that maps the
    /// laid-out outlines back into sketch coordinates.
    fn text_path_in_frame(&self, style: &TextStyle, frame: Option<Rigid2>) -> Result<Option<(Vec<Vec2>, Option<Rigid2>)>> {
        let Some(id) = &style.path else {
            return Ok(None);
        };
        let ci = self.curve_index(id).ok_or_else(|| SketchError::Invalid(format!("the text's path `{id}` is not a curve of this sketch")))?;
        let of_text = self.curves.get(ci).and_then(|c| c.link.as_deref()).and_then(|l| self.link(l)).is_some_and(|l| l.kind == LinkKind::Text);
        if of_text {
            return Err(SketchError::Invalid("a text cannot follow the outline of a text".into()));
        }
        if let Some(frame) = frame {
            if let Some(crate::model::CurveKind::Circle { c, r }) = self.curves.get(ci).map(|cu| &cu.kind)
                && let Some(center) = self.point(*c)
            {
                let mut pts: Vec<Vec2> = cad_values::Loop2::circle(Vec2::ZERO, *r).polyline(1e-3).into_iter().collect();
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
                let out_frame = Rigid2::onto(Vec2::ZERO, Vec2::X, center, frame.vector(Vec2::X)).unwrap_or(frame);
                return Ok(Some((pts, Some(out_frame))));
            }
            let pts = self.polyline(ci);
            if matches!(Path::prepare(&pts), Ok((_, None))) {
                let inv = frame.inverse();
                let local = pts.into_iter().map(|p| inv.point(p)).collect();
                return Ok(Some((local, Some(frame))));
            }
            return Ok(Some((pts, None)));
        }
        Ok(Some((self.polyline(ci), None)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptGroup {
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Oriya,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Thai,
    Lao,
    Tibetan,
    Myanmar,
    Khmer,
    TaiViet,
    Limbu,
    TaiLe,
    NewTaiLue,
    Buginese,
    TaiTham,
    Balinese,
    Sundanese,
    Batak,
    Lepcha,
    OlChiki,
    Saurashtra,
    Javanese,
    Cham,
    MeeteiMayek,
    Grantha,
    Modi,
    Other,
}

fn complex_script_group(ch: char) -> Option<ScriptGroup> {
    Some(match u32::from(ch) {
        0x0900..=0x097F | 0xA8E0..=0xA8FF | 0x11B00..=0x11B5F => ScriptGroup::Devanagari,
        0x0980..=0x09FF => ScriptGroup::Bengali,
        0x0A00..=0x0A7F => ScriptGroup::Gurmukhi,
        0x0A80..=0x0AFF => ScriptGroup::Gujarati,
        0x0B00..=0x0B7F => ScriptGroup::Oriya,
        0x0B80..=0x0BFF | 0x11FC0..=0x11FFF => ScriptGroup::Tamil,
        0x0C00..=0x0C7F => ScriptGroup::Telugu,
        0x0C80..=0x0CFF => ScriptGroup::Kannada,
        0x0D00..=0x0D7F => ScriptGroup::Malayalam,
        0x0D80..=0x0DFF | 0x111E0..=0x111FF => ScriptGroup::Sinhala,
        0x0E00..=0x0E7F => ScriptGroup::Thai,
        0x0E80..=0x0EFF => ScriptGroup::Lao,
        0x0F00..=0x0FFF => ScriptGroup::Tibetan,
        0x1000..=0x109F | 0xA9E0..=0xA9FF | 0xAA60..=0xAA7F => ScriptGroup::Myanmar,
        0x1780..=0x17FF | 0x19E0..=0x19FF => ScriptGroup::Khmer,
        0x1900..=0x194F => ScriptGroup::Limbu,
        0x1950..=0x197F => ScriptGroup::TaiLe,
        0x1980..=0x19DF => ScriptGroup::NewTaiLue,
        0x1A00..=0x1A1F => ScriptGroup::Buginese,
        0x1A20..=0x1AAF => ScriptGroup::TaiTham,
        0x1B00..=0x1B7F => ScriptGroup::Balinese,
        0x1B80..=0x1BBF => ScriptGroup::Sundanese,
        0x1BC0..=0x1BFF => ScriptGroup::Batak,
        0x1C00..=0x1C4F => ScriptGroup::Lepcha,
        0x1C50..=0x1C7F => ScriptGroup::OlChiki,
        0xA880..=0xA8DF => ScriptGroup::Saurashtra,
        0xA980..=0xA9DF => ScriptGroup::Javanese,
        0xAA00..=0xAA5F => ScriptGroup::Cham,
        0xAA80..=0xAADF => ScriptGroup::TaiViet,
        0xAAE0..=0xAAFF | 0xABC0..=0xABFF => ScriptGroup::MeeteiMayek,
        0x11300..=0x1137F => ScriptGroup::Grantha,
        0x11600..=0x1165F => ScriptGroup::Modi,
        _ => return None,
    })
}

/// Whether `ch` belongs to an Indic or other complex LTR script that requires OpenType shaping
/// (conjuncts, virama, pre-base/reordered matras, mark attachment) rather than codepoint-by-codepoint placement.
pub(crate) fn is_complex_script(ch: char) -> bool {
    complex_script_group(ch).is_some() || matches!(u32::from(ch), 0x1CD0..=0x1CFF)
}

fn char_script_group(ch: char) -> Option<ScriptGroup> {
    if matches!(u32::from(ch), 0x0951..=0x0954 | 0x1CD0..=0x1CFF | 0x200C..=0x200D) {
        return None;
    }
    if let Some(group) = complex_script_group(ch) {
        return Some(group);
    }
    if ch.is_ascii_whitespace() || ch.is_ascii_digit() || ch.is_ascii_punctuation() {
        return None;
    }
    ch.is_alphabetic().then_some(ScriptGroup::Other)
}

/// Splits `text` (located at byte offset `base`) into contiguous script-homogeneous byte ranges so
/// `harfrust::UnicodeBuffer::guess_segment_properties` assigns each complex-script piece its own script.
pub(crate) fn split_script_runs(text: &str, base: usize) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut start = 0usize;
    let mut current: Option<ScriptGroup> = None;
    for (at, ch) in text.char_indices() {
        let Some(group) = char_script_group(ch) else {
            continue;
        };
        match current {
            None => current = Some(group),
            Some(prev) if prev == group => {}
            Some(_) => {
                runs.push(base + start..base + at);
                start = at;
                current = Some(group);
            }
        }
    }
    runs.push(base + start..base + text.len());
    runs
}

/// The font's capital height in font units: from its OS/2 table, else the top of its `H`, else
/// 70 % of the em.
fn cap_height(face: &ttf_parser::Face) -> f64 {
    face.capital_height()
        .map(f64::from)
        .filter(|c| *c > 0.0)
        .or_else(|| face.glyph_index('H').and_then(|g| face.glyph_bounding_box(g)).map(|b| f64::from(b.y_max)).filter(|c| *c > 0.0))
        .unwrap_or(f64::from(face.units_per_em().max(1)) * 0.7)
}

#[cfg(test)]
#[path = "text_style_tests.rs"]
mod style_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::TextCorner;

    #[test]
    fn letters_have_closed_outlines_at_the_cap_height() {
        let g = text_geometry("HO", Vec2::new(5.0, 0.0), 10.0, 0.0).unwrap();
        assert!(!g.is_empty());
        let ys: Vec<f64> = g
            .iter()
            .flat_map(|x| match *x {
                LinkGeom::Line(a, b) => vec![a.y, b.y],
                LinkGeom::Conic { a, b, .. } => vec![a.y, b.y],
                _ => vec![],
            })
            .collect();
        let top = ys.iter().cloned().fold(f64::MIN, f64::max);
        assert!((top - 10.0).abs() < 0.3, "{top}");
        assert!(g.iter().any(|x| matches!(x, LinkGeom::Conic { .. })), "O has curves");
        assert!(text_geometry("x", Vec2::ZERO, -1.0, 0.0).is_err());
        assert!(text_geometry(&"x".repeat(2000), Vec2::ZERO, 1.0, 0.0).is_err());
        // Empty text makes nothing (not an error here; the command rejects it).
        assert!(text_geometry("", Vec2::ZERO, 1.0, 0.0).unwrap().is_empty());
    }

    #[test]
    fn a_font_file_gives_the_same_outlines_and_unknown_fonts_are_errors() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/liberation-sans/LiberationSans-Regular.ttf");
        let by_file = text_geometry_in(Some(&path.to_string_lossy()), "A7_L", Vec2::ZERO, 8.0, 0.0).unwrap();
        assert_eq!(by_file, text_geometry("A7_L", Vec2::ZERO, 8.0, 0.0).unwrap());
        let e = text_geometry_in(Some("No Such Family 12345"), "A", Vec2::ZERO, 8.0, 0.0).unwrap_err().to_string();
        assert!(e.contains("unknown font"), "{e}");
    }

    #[test]
    fn a_glyph_keeps_a_cubic_beside_a_counter() {
        let v = Vec2::new;
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 30.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        ob.cubic(v(0.05, -0.001), v(8.0, -0.04), v(12.0, 0.0));
        ob.line(v(12.0, 30.0));
        ob.line(v(0.0, 30.0));
        ob.line(Vec2::ZERO);
        ttf_parser::OutlineBuilder::move_to(&mut ob, 5.0, -0.002);
        ob.line(v(7.0, -0.002));
        ob.line(v(7.0, 1.0));
        ob.line(v(5.0, 1.0));
        ob.line(v(5.0, -0.002));
        ob.finish();
        assert!(matches!(ob.loops[0][0], Seg2::Cubic { .. }));
    }

    #[test]
    fn cubic_outlines_stay_exact_splines() {
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: Vec::new(),
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 30.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        ttf_parser::OutlineBuilder::move_to(&mut ob, 0.0, 0.0);
        ttf_parser::OutlineBuilder::curve_to(&mut ob, 0.0, 10.0, 10.0, 10.0, 10.0, 0.0);
        // A cubic with its controls on the chord is a line.
        ttf_parser::OutlineBuilder::curve_to(&mut ob, 7.0, 0.0, 3.0, 0.0, 0.0, 0.0);
        let out: Vec<LinkGeom> = ob.loops.iter().flatten().filter_map(LinkGeom::from_seg).collect();
        assert_eq!(out.len(), 2);
        assert!(matches!(&out[0], LinkGeom::Spline { pts, control: true, degree: 3, .. } if pts.len() == 4));
        assert!(matches!(out[1], LinkGeom::Line(..)));
    }

    #[test]
    fn a_glyph_without_hooks_keeps_identical_curves() {
        let data = crate::fonts::font_data(None).unwrap();
        let metrics = TextMetrics::new(&data, &TextStyle::default()).unwrap();
        let id = metrics.face.glyph_index('O').unwrap();
        let build = |noise| {
            let mut ob = Outline {
                replacements: Vec::new(),
                loops: Vec::new(),
                start: Vec2::ZERO,
                cur: Vec2::ZERO,
                noise,
                map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
            };
            metrics.face.outline_glyph(id, &mut ob);
            ob.finish();
            ob.loops
        };
        assert_eq!(build(0.0), build(metrics.cap * GLYPH_NOISE_FRACTION));
        // A regular cubic also keeps every control point bit for bit.
        let points = [Vec2::ZERO, Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)];
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 0.06,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        ob.cubic(points[1], points[2], points[3]);
        assert_eq!(ob.loops[0][0], Seg2::Cubic { p0: points[0], p1: points[1], p2: points[2], p3: points[3] });
    }

    #[test]
    fn ordinary_letters_have_no_curve_to_cut() {
        let data = crate::fonts::font_data(None).unwrap();
        let metrics = TextMetrics::new(&data, &TextStyle::default()).unwrap();
        for letter in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars() {
            let loops = metrics.outline(metrics.face.glyph_index(letter).unwrap());
            for corner in [TextCorner::Pointed, TextCorner::Flat] {
                assert_eq!(text_corners::cut(&loops, metrics.cap * GLYPH_NOISE_FRACTION, text_corners::Cut::shortest(corner)), None, "{letter}");
            }
        }
    }

    /// A letter's direction has no part in whether it needs a corner, so turned copies share the
    /// upright letter's answer and are cut as it is.
    #[test]
    fn turned_copies_of_a_letter_share_one_answer() {
        let font = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/text-tight-curves.otf");
        let data = crate::fonts::font_data(Some(font)).unwrap();
        let (height, style) = (5.0, TextStyle::default());
        let lay = |degrees: f64| {
            let (geom, ..) = lay_text_in(&[], &data, false, "M", Vec2::ZERO, height, degrees.to_radians(), &style, None).unwrap();
            let source = LinkSource::Text {
                text: String::new(),
                at: Vec2::ZERO,
                height,
                angle: 0.0,
                font: None,
                style: Default::default(),
                exprs: Default::default(),
                color: None,
            };
            let mut sketch = Sketch::default();
            sketch.add_link(LinkKind::Text, source, &geom).unwrap();
            let profiles = crate::profiles::without_text_counters(&sketch, crate::profiles::find_profiles(&sketch));
            (geom.len(), profiles.iter().map(|p| p.region.area()).sum::<f64>())
        };
        let before = text_corners::WORKED_OUT.get();
        let (curves, area) = lay(0.0);
        // As drawn M has thirteen segments: corners add to them.
        assert!(curves > 13, "{curves}");
        for degrees in [17.0, 45.0, 90.0, 137.0, 180.0, -60.0] {
            let (turned_curves, turned_area) = lay(degrees);
            assert!(turned_curves > 13, "{degrees}: {turned_curves}");
            assert!((turned_area - area).abs() < 1e-4 * area, "{degrees}: {turned_area} (upright {area})");
        }
        assert_eq!(text_corners::WORKED_OUT.get() - before, 1);
    }

    /// `text-turned-curves.otf` has two letters of our own whose curves pass upright and fail
    /// turned. A's radius is just above the smallest the kernel takes for its box upright, and below
    /// it for the larger box it has turned. B's is far too small, and a bar stands so close to the
    /// place that the corner's box touches the bar's once it is turned.
    #[test]
    fn a_letter_is_cut_alike_whatever_way_it_faces() {
        let font = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/text-turned-curves.otf");
        let data = crate::fonts::font_data(Some(font)).unwrap();
        let style = TextStyle::default();
        for (letter, drawn) in [("A", 2), ("B", 6), ("H", 4)] {
            for height in [3.0, 5.0, 12.0, 19.05, 50.0] {
                let lay = |degrees: f64| lay_text_in(&[], &data, false, letter, Vec2::ZERO, height, degrees.to_radians(), &style, None).unwrap().0;
                let upright = lay(0.0);
                assert_eq!(upright.len() > drawn, letter != "H", "{letter} {height}: {}", upright.len());
                for degrees in [15.0, 30.0, 45.0, 60.0, 75.0, 90.0, 135.0, 200.0, -10.0] {
                    assert_eq!(lay(degrees).len(), upright.len(), "{letter} {height} at {degrees}");
                }
            }
        }
    }

    #[test]
    fn a_synthetic_text_arch_gets_a_sharp_corner_and_extrudes() {
        // Independent synthetic outline: no font data is used here.
        for scale in [1.0, 4.0, 16.0] {
            let mut ob = Outline {
                replacements: Vec::new(),
                loops: vec![vec![]],
                start: Vec2::ZERO,
                cur: Vec2::ZERO,
                noise: 12.0 * scale / 500.0,
                map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
            };
            ob.cubic(Vec2::new(12.0, 12.0) * scale, Vec2::new(0.02, 12.0) * scale, Vec2::new(12.0, 0.0) * scale);
            ob.line(Vec2::ZERO);
            ob.finish();
            let corner = text_corners::corner_for(&ob.loops, ob.noise, 12.0 * scale).unwrap();
            assert_eq!(corner, Some(text_corners::Cut::shortest(TextCorner::Pointed)));
            let segs = text_corners::cut(&ob.loops, ob.noise, corner.unwrap()).unwrap().remove(0);
            assert_eq!(segs.iter().filter(|s| matches!(s, Seg2::Line { .. })).count(), 3);
            let region = solidcraft_kernel::api::record::Region2 { outer: solidcraft_kernel::api::record::Loop2 { segs }, holes: vec![] };
            let body = solidcraft_kernel::extrude_planar_regions(&solidcraft_kernel::api::record::Plane::XY, &[region], 0.0, 19.05).unwrap();
            assert!(solidcraft_kernel::failing_check(&body).unwrap().passed());
        }
    }

    /// The arch is y = 36 t (1 - t), highest at t = 1/2: (6.0075, 9). A spike of the same contour
    /// rises inside it to 8.995. The tight stretch has to be 0.0015 wide (the box diagonal, 15, over
    /// 10000), which the arch is only below 8.984, so the corner's box holds the spike's tip.
    #[test]
    fn a_tight_arch_beside_its_own_contour_keeps_its_curve() {
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 12.0 / 500.0,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        let points = [Vec2::ZERO, Vec2::new(12.0, 12.0), Vec2::new(0.02, 12.0), Vec2::new(12.0, 0.0)];
        ob.cubic(points[1], points[2], points[3]);
        for to in [Vec2::new(6.25, 0.0), Vec2::new(6.0075, 8.995), Vec2::new(5.75, 0.0), Vec2::ZERO] {
            ob.line(to);
        }
        ob.finish();
        for corner in [TextCorner::Pointed, TextCorner::Flat] {
            assert_eq!(text_corners::cut(&ob.loops, ob.noise, text_corners::Cut::shortest(corner)), None, "nothing is replaced");
        }
        assert_eq!(ob.loops[0].len(), 5);
        assert_eq!(ob.loops[0][0], Seg2::Cubic { p0: points[0], p1: points[1], p2: points[2], p3: points[3] });
    }

    /// A block 12 high whose left side starts with a handle turned back on it: just past the turn its
    /// radius is 0.00048, under its limit of 0.0012 (the box diagonal, 12.2, over 10000), and the
    /// kernel refuses it as drawn. The contour ends 4e-7 from where it began, as a font's rounded
    /// steps leave it, so a line that long closes it there. The curve before that line meets the
    /// side all the same, so it is none that the corner has to stay clear of.
    #[test]
    fn a_tight_curve_where_the_contour_closes_a_rounding_error_off_gets_its_corner() {
        let v = Vec2::new;
        for gap in [0.0, 4e-7] {
            let mut ob = Outline {
                replacements: Vec::new(),
                loops: vec![vec![]],
                start: Vec2::ZERO,
                cur: Vec2::ZERO,
                noise: 12.0 / 500.0,
                map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
            };
            ob.cubic(v(-0.05, 0.06), v(-0.2, -8.0), v(-2.0, -12.0));
            ob.line(v(3.0, -12.0));
            ob.line(v(3.0, -1.0));
            ob.cubic(v(2.0, 0.3), v(1.0, 0.2), v(0.0, gap));
            ob.line(Vec2::ZERO);
            ob.finish();
            assert_eq!(ob.loops[0].len(), if gap > 0.0 { 5 } else { 4 });
            assert!(matches!(ob.loops[0][0], Seg2::Cubic { .. }), "the side bends too far to be a line");
            let how = text_corners::corner_for(&ob.loops, ob.noise, 12.0).unwrap();
            assert!(how.is_some(), "no corner with a gap of {gap}");
        }
    }

    #[test]
    fn a_glyph_with_a_short_forward_handle_extrudes() {
        let v = Vec2::new;
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 0.06,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        ob.cubic(v(0.0001, -0.0001), v(12.0, 0.0), v(12.0, 0.0));
        assert_eq!(ob.loops[0], vec![Seg2::Line { a: Vec2::ZERO, b: v(12.0, 0.0) }]);
        ob.line(v(12.0, 30.0));
        ob.line(v(0.0, 30.0));
        ob.line(Vec2::ZERO);
        let region =
            solidcraft_kernel::api::record::Region2 { outer: solidcraft_kernel::api::record::Loop2 { segs: ob.loops.remove(0) }, holes: vec![] };
        let body = solidcraft_kernel::extrude_planar_regions(&solidcraft_kernel::api::record::Plane::XY, &[region], 0.0, 3.0).unwrap();
        assert!(solidcraft_kernel::failing_check(&body).unwrap().passed());
        // A larger excursion must remain a cubic, even with a reversed handle.
        ob.cur = Vec2::ZERO;
        ob.cubic(v(-4.0, -1.0), v(12.0, 0.0), v(12.0, 0.0));
        assert!(matches!(ob.loops.last().unwrap().last(), Some(Seg2::Cubic { .. })));
    }

    #[test]
    fn a_glyph_with_a_reversed_cubic_handle_extrudes() {
        // Original millimeter stem: the lower edge initially turns left before
        // returning right, with the far handle collapsed.
        let v = |x, y| Vec2::new(x, y);
        let region = solidcraft_kernel::api::record::Region2 {
            outer: solidcraft_kernel::api::record::Loop2 {
                segs: vec![
                    Seg2::Cubic { p0: v(0.0, 0.0), p1: v(-0.4, -0.001), p2: v(12.0, 0.0), p3: v(12.0, 0.0) },
                    Seg2::Line { a: v(12.0, 0.0), b: v(12.0, 30.0) },
                    Seg2::Line { a: v(12.0, 30.0), b: v(0.0, 30.0) },
                    Seg2::Line { a: v(0.0, 30.0), b: v(0.0, 0.0) },
                ],
            },
            holes: vec![],
        };
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 30.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        for seg in region.outer.segs {
            match seg {
                Seg2::Cubic { p1, p2, p3, .. } => ob.cubic(p1, p2, p3),
                Seg2::Line { b, .. } => ob.line(b),
                other => panic!("the test outline has only lines and cubics, not {other:?}"),
            }
        }
        let region =
            solidcraft_kernel::api::record::Region2 { outer: solidcraft_kernel::api::record::Loop2 { segs: ob.loops.remove(0) }, holes: vec![] };
        let body = solidcraft_kernel::extrude_planar_regions(&solidcraft_kernel::api::record::Plane::XY, &[region], 0.0, 3.0).unwrap();
        let check = solidcraft_kernel::failing_check(&body).unwrap();
        assert!(check.passed(), "{check:?}");
    }

    /// #37338: the stem of Constantia's capital L at 8 mm. A TrueType curve's control point lies 0.01 mm past the
    /// curve's end, so the curve runs past that end and turns back over the straight stem after it.
    #[test]
    fn a_glyph_with_a_quadratic_past_its_end_extrudes() {
        let v = Vec2::new;
        let new = || Outline {
            replacements: Vec::new(),
            loops: vec![vec![]],
            start: Vec2::ZERO,
            cur: v(2.5405, 6.7539),
            noise: 8.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        let mut ob = new();
        ob.start = ob.cur;
        ob.quad(v(2.5377, 6.3727), v(2.5377, 6.3841));
        for p in [v(2.5377, 0.0), v(0.0, 0.0), v(0.0, 6.7539), v(2.5405, 6.7539)] {
            ob.line(p);
        }
        ob.finish();
        let first = ob.loops[0][0];
        let region =
            solidcraft_kernel::api::record::Region2 { outer: solidcraft_kernel::api::record::Loop2 { segs: ob.loops.remove(0) }, holes: vec![] };
        let body = solidcraft_kernel::extrude_planar_regions(&solidcraft_kernel::api::record::Plane::XY, &[region], 0.0, 2.0).unwrap();
        let check = solidcraft_kernel::failing_check(&body).unwrap();
        assert!(check.passed(), "{check:?}");
        assert_eq!(first, Seg2::Line { a: v(2.5405, 6.7539), b: v(2.5377, 6.3841) });
        // Exact otherwise: a curve that does not turn back, however short or flat, and one that turns back by more
        // than the noise.
        for (apex, to) in [(v(2.5377, 6.5), v(2.5377, 6.3841)), (v(2.5405, 6.7530), v(2.5377, 6.3841)), (v(2.5377, 6.0), v(2.5377, 6.3841))] {
            let mut ob = new();
            ob.quad(apex, to);
            assert_eq!(ob.loops[0][0], Seg2::Conic { a: v(2.5405, 6.7539), apex, b: to, w: 1.0 }, "{apex:?}");
        }
    }

    /// The straightened curve goes back to the conic it was when another contour of the glyph lies too near it.
    #[test]
    fn a_quadratic_past_its_end_stays_exact_beside_another_contour() {
        let v = Vec2::new;
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: Vec::new(),
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 0.06,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        use ttf_parser::OutlineBuilder as _;
        ob.move_to(0.0, 0.0);
        ob.quad(v(12.02, 0.01), v(12.0, 0.0));
        ob.line(v(12.0, 30.0));
        ob.line(v(0.0, 30.0));
        ob.close();
        ob.move_to(5.0, 0.03);
        ob.line(v(7.0, 0.03));
        ob.line(v(7.0, 1.0));
        ob.close();
        assert!(matches!(ob.loops[0][0], Seg2::Line { .. }));
        ob.finish();
        assert_eq!(ob.loops[0][0], Seg2::Conic { a: Vec2::ZERO, apex: v(12.02, 0.01), b: v(12.0, 0.0), w: 1.0 });
    }

    /// #26442: a cubic whose handle on an end lies on that end (as some fonts draw the point
    /// where two curves of a letter meet) stays the cubic it is, its handles as given: no
    /// polynomial or rational curve traces the same points with a non-zero speed there, and the
    /// kernel takes the zero-speed end as it is.
    #[test]
    fn cubics_with_a_collapsed_handle_stay_exact() {
        use ttf_parser::OutlineBuilder as _;
        let mut ob = Outline {
            replacements: Vec::new(),
            loops: Vec::new(),
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 30.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        ob.move_to(0.0, 0.0);
        ob.curve_to(6.0, 0.0, 10.0, 10.0, 10.0, 10.0);
        ob.curve_to(10.0, 10.0, 6.0, 20.0, 0.0, 20.0);
        ob.close();
        let out: Vec<LinkGeom> = ob.loops.iter().flatten().filter_map(LinkGeom::from_seg).collect();
        let v = Vec2::new;
        let tip = v(10.0, 10.0);
        let cubic = |g: &LinkGeom| match g {
            LinkGeom::Spline { pts, control: true, degree: 3, .. } => Some(pts.clone()),
            _ => None,
        };
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(cubic(&out[0]), Some(vec![v(0.0, 0.0), v(6.0, 0.0), tip, tip]));
        assert_eq!(cubic(&out[1]), Some(vec![tip, tip, v(6.0, 20.0), v(0.0, 20.0)]));
        assert!(matches!(out[2], LinkGeom::Line(..)));
    }

    /// A CFF2 glyph's last contour comes without `close` (#20813): walking it ends with its closing
    /// line all the same, and a contour the font did close gets nothing more.
    #[test]
    fn a_glyphs_last_contour_is_closed_when_the_font_leaves_it_open() {
        use ttf_parser::OutlineBuilder as _;
        let new = || Outline {
            replacements: Vec::new(),
            loops: Vec::new(),
            start: Vec2::ZERO,
            cur: Vec2::ZERO,
            noise: 30.0 * GLYPH_NOISE_FRACTION,
            map: Box::new(|x, y| Vec2::new(f64::from(x), f64::from(y))),
        };
        // A "1" as Noto Sans CJK JP's CFF2 gives it: two closed contours walked the way ttf-parser
        // walks them, the first closed by the second's move, the last never closed.
        let mut ob = new();
        ob.move_to(0.0, 0.0);
        ob.line_to(10.0, 0.0);
        ob.line_to(10.0, 10.0);
        ob.close();
        ob.move_to(95.0, 0.0);
        ob.line_to(453.0, 0.0);
        ob.line_to(453.0, 33.0);
        ob.line_to(95.0, 33.0);
        ob.finish();
        assert_eq!(ob.loops.len(), 2);
        for l in &ob.loops {
            let ends: Vec<_> = l.iter().map(|s| (s.start(), s.end())).collect();
            assert!(ends.windows(2).all(|w| w[0].1 == w[1].0), "{l:?}");
            assert_eq!(ends.last().map(|e| e.1), ends.first().map(|e| e.0), "the loop ends where it starts: {l:?}");
        }
        assert_eq!(ob.loops[1].len(), 4, "the closing line is added once");
        // Closed by the font: unchanged.
        let mut ob = new();
        ob.move_to(0.0, 0.0);
        ob.line_to(10.0, 0.0);
        ob.line_to(10.0, 10.0);
        ob.close();
        ob.finish();
        assert_eq!(ob.loops[0].len(), 3);
    }

    #[test]
    fn complex_scripts_route_through_shaping_while_latin_stays_unshaped() {
        for ch in ['A', 'z', 'é', '1', ' '] {
            assert!(!is_complex_script(ch), "{ch:?}");
        }
        for ch in ['न', '्', 'ि', 'क', 'ਕ', 'ક', 'କ', 'க', 'క', 'ಕ', 'ക', 'ක', 'ก', 'ກ', 'ཀ', 'က', 'ក'] {
            assert!(is_complex_script(ch), "{ch:?}");
        }
        let font = crate::fonts::font_data(None).unwrap();
        let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
        let k = m.scale(10.0).unwrap();
        assert!(m.shaped("office AVAV", k, None).is_none(), "Latin must stay unshaped");
        assert!(m.shaped("नमस्ते दुनिया", k, None).is_some(), "Devanagari must route through harfrust shaping");
        assert!(m.shaped("\u{AA80}\u{AAB2}", k, None).is_some(), "Tai Viet must route through harfrust shaping");
        assert_eq!(split_script_runs("\u{0915}\u{1CD0}", 0), vec![0.."\u{0915}\u{1CD0}".len()]);
        assert_eq!(split_script_runs("\u{0995}\u{0951}", 0), vec![0.."\u{0995}\u{0951}".len()]);
        assert_eq!(split_script_runs("\u{1B13}\u{A98F}", 0), vec![0..3, 3..6]);
        assert_eq!(split_script_runs("abc क्षि", 0), vec![0..4, 4.."abc क्षि".len()]);
    }
}
