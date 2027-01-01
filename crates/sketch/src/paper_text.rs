//! Text on paper (#4890 B1b): a text laid out by [`TextMetrics`], the rule sketch text draws and
//! measures with, as the paper scene's runs of placed glyphs ([`TextRun`]), with the fonts they
//! are set in ([`Font`]), each holding the glyphs its runs place.
//!
//! - A text is set in the font family its drawing names (#4890 F1): an installed family, found as
//!   sketch text finds one ([`find_style_in`]), or the built-in Liberation Sans for none. A family
//!   that isn't installed, or whose face can't be set on paper, is set in the built-in font, and
//!   [`paper_font_note`] says so. A run names its font by the font's id ([`Font::id`]).
//! - Bold takes the family's bold face, and is refused without one; an italic takes its italic
//!   face, or leans as sketch text's made-up italic does.
//! - A face is admitted once a process, the first time it is asked for (#4890 F2). Any face with
//!   outlines is: a variable one at Regular on its weight axis, whatever its default instance (a PDF
//!   draws the outlines set here), with the cap height sketch text scales it by, and what its tables
//!   lack made up for:
//!   - a PostScript name of what a PDF name can hold of its own, else of its family and style, else
//!     `Font-` and the start of its id;
//!   - without a `post` table, no italic angle, and a fixed pitch when every glyph advances alike;
//!   - its stem width measured across its `l` (no table gives it), else from its weight (a PDF reader
//!     uses it only to choose a stand-in, never for an embedded font).
//!
//!   How a PDF may carry it ([`Embed`]) comes from its embedding permissions. A bitmap or colour-only
//!   face, with no outlines to fill, is refused.
//! - A missing diameter sign falls back directly to the bundled drawing symbols. Other missing
//!   characters fall back to an installed font ([`fallback`]), then to bundled drawing symbols.
//!   Each fallback uses the same em size as the text's own font, on its baseline and pitch. The
//!   runs of a line split by direction, then by font. A space, a digit or punctuation stays with the
//!   run it follows when that font has it; a mark stays with its letter. A font fallen back to is
//!   shaped, with the drawing's language, and takes its nearest style: bold or italic isn't refused
//!   for it. A character no font has is refused by name: sketch's `?` stand-in is never set on paper.
//! - The search for those fonts reads whole files for the known ones and hashes the ones it finds,
//!   so the window never waits for it: [`paper_text_now`] asks a thread (`font-search`) and refuses
//!   with [`SketchError::FontPending`] until the answers are in. Answers, misses too, are kept for
//!   the process. [`paper_text`] does the search where it is called. A sheet sets its texts through
//!   [`PaperFonts`], which makes that choice once, and reads each answer as an [`Outcome`].
//! - The browser has no font folders: there the web covers Arabic, Chinese, Japanese and Korean, a
//!   font each ([`fallback`]). Text is refused with [`SketchError::FontPending`], whichever way it's
//!   asked for, until each font it asked the web app for has come or failed.
//! - Lines break at `\n` (and between words, to a width: [`paper_lines`]), a line pitch apart,
//!   and are aligned as sketch text's are. Runs split by direction, font and the scene's per-run
//!   bounds. Every run of a line starts where the line does, its glyphs placed along the whole line.
//!   A text is measured once ([`PaperLines`]) and set from what was measured.

use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use cad_values::{Loop2, Vec2};
use sha2::{Digest, Sha256};
use solidcraft_geom::paper::text::{
    Cluster, Embed, Font, FontFlags, FontGlyph, FontMetrics, MAX_FONT_FAMILY, MAX_POSTSCRIPT_NAME, MAX_RUN_GLYPHS, MAX_RUN_TEXT_BYTES, PlacedGlyph,
    TextRun, is_postscript_char,
};
use solidcraft_geom::prelude::*;

use crate::fonts::fallback::{self, Han, Query};
use crate::fonts::{
    DEFAULT_FONT_FAMILY, FontData, check_family, drawing_symbols, face_at, face_family, find_style_in, font_data, font_dirs, normalize,
    variable_regular,
};
use crate::model::{Result, SketchError};
use crate::text::{LaidLine, MAX_TEXT_CHARS, MixedLineError, Run, SLANT_DEG, TextMetrics, TextStyle, check_height, check_spacing};

/// Most characters in one text on paper: as many as a note's or a cell's text holds
/// ([`solidcraft_geom::cell::MAX_TEXT_BYTES`], at least a byte each), so any text a sheet keeps is set.
/// A sketch's text, which becomes sketch curves, keeps [`MAX_TEXT_CHARS`]; text on paper is held by
/// its scene's records instead ([`solidcraft_geom::paper::MAX_RECORDS`]).
pub const MAX_PAPER_TEXT_CHARS: usize = solidcraft_geom::cell::MAX_TEXT_BYTES;

/// Most faces kept admitted at once (each holds its file's bytes); past it the table starts again.
const MAX_ADMITTED: usize = 16;

/// Faces admitted for paper, by file (None: the built-in font) and face index: each one's record
/// with no glyphs yet, or why it can't be set on paper.
type Admitted = HashMap<(Option<PathBuf>, u32), std::result::Result<Font, String>>;
static ADMITTED: OnceLock<Mutex<Admitted>> = OnceLock::new();
static DRAWING_SYMBOLS_ON_PAPER: OnceLock<std::result::Result<Font, String>> = OnceLock::new();
const DRAWING_SYMBOLS: [char; 4] = ['↧', '⌀', '⌴', '⌵'];

/// `text` on paper in the font `family` (None or empty: the built-in font), in the drawing's
/// `language`, its first line's baseline starting at `at` (sheet mm) and turned `angle` radians about
/// it, at a capital height of `height` mm, set in `style` (which follows no path on paper). Its runs,
/// and the fonts they use (each once, in order of id, holding the glyphs its runs place); None when
/// it sets no glyph (empty lines only). Fonts to fall back to are searched for here.
pub fn paper_text(
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
    paper_text_in(&font_dirs(), text, family, language, at, height, angle, style)
}

/// [`paper_text`] with the fonts installed in `dirs`.
#[allow(clippy::too_many_arguments)]
pub fn paper_text_in(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
    set_text(dirs, text, family, language, (at, height, angle), style, true)
}

/// [`paper_text_in`] for the window's thread: the search for fonts to fall back to runs on a thread
/// of its own, and this refuses with [`SketchError::FontPending`] until its answers are in.
#[allow(clippy::too_many_arguments)]
pub fn paper_text_now(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
    set_text(dirs, text, family, language, (at, height, angle), style, false)
}

fn set_text(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    (at, height, angle): (Vec2, f64, f64),
    style: &TextStyle,
    wait: bool,
) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
    measure(dirs, text, family, language, height, None, style, wait)?.set(at, angle)
}

/// Original logical text and its association with the runs returned by the paper producer.
/// Ranges are UTF-8 bytes in `text`, in the unchanged paint order of the runs. Only the producer
/// issues this capability; it is not deserialized from a public scene or inferred from placement.
#[derive(Debug)]
pub struct PaperTextFlow {
    text: String,
    run_ranges: Vec<std::ops::Range<u32>>,
    run_fingerprints: Vec<[u8; 32]>,
}

impl PaperTextFlow {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn run_ranges(&self) -> &[std::ops::Range<u32>] {
        &self.run_ranges
    }

    /// Check the exact records a writer is about to use, without resolving a font or shaping.
    /// Changing text, glyphs, clusters, font identity, placement or run order invalidates the binding.
    pub fn check_runs<'a>(&self, runs: impl IntoIterator<Item = &'a TextRun>) -> Result<()> {
        let mut count = 0usize;
        let mut records = 0usize;
        for run in runs {
            let range = self.run_ranges.get(count).ok_or_else(|| flow_invalid("more runs than the producer issued"))?;
            let fingerprint = self.run_fingerprints.get(count).ok_or_else(|| flow_invalid("missing producer fingerprint"))?;
            let logical = self.text.get(range.start as usize..range.end as usize).ok_or_else(|| flow_invalid("invalid original-text range"))?;
            if logical != run.text || &flow_fingerprint(run, &mut records)? != fingerprint {
                return Err(flow_invalid("a run differs from its producer-issued source binding"));
            }
            count = count.checked_add(1).ok_or_else(|| flow_invalid("run count overflow"))?;
        }
        if count != self.run_ranges.len() || count != self.run_fingerprints.len() {
            return Err(flow_invalid("fewer runs than the producer issued"));
        }
        Ok(())
    }

    fn issue(text: &str, runs: &[TextRun], run_ranges: Vec<std::ops::Range<u32>>) -> Result<Self> {
        if text.chars().take(MAX_TEXT_CHARS + 1).count() > MAX_TEXT_CHARS
            || text.len() > MAX_RUN_TEXT_BYTES
            || runs.len() > MAX_TEXT_CHARS
            || run_ranges.len() != runs.len()
        {
            return Err(flow_invalid("original-text or run count exceeds its bound"));
        }
        // A sorted view checks coverage, without changing the records' paint order. All non-LF
        // bytes belong to exactly one run; gaps are the original line breaks, including empty lines.
        let mut order = Vec::new();
        order.try_reserve_exact(run_ranges.len()).map_err(|_| flow_invalid("cannot allocate bounded source-range validation"))?;
        order.extend(0..run_ranges.len());
        order.sort_unstable_by_key(|&i| run_ranges.get(i).map(|range| (range.start, range.end)));
        let mut end = 0usize;
        for index in order {
            let range = run_ranges.get(index).ok_or_else(|| flow_invalid("missing original-text range"))?;
            let run = runs.get(index).ok_or_else(|| flow_invalid("missing source run"))?;
            let (start, next) = (range.start as usize, range.end as usize);
            let gap = text.get(end..start).ok_or_else(|| flow_invalid("overlapping or non-UTF-8 original-text ranges"))?;
            let logical = text.get(start..next).ok_or_else(|| flow_invalid("invalid original-text range"))?;
            if start >= next || gap.bytes().any(|byte| byte != b'\n') || logical.contains('\n') || logical != run.text {
                return Err(flow_invalid("original-text ranges must cover each run exactly and omit only LF line breaks"));
            }
            end = next;
        }
        if text.get(end..).is_none_or(|tail| tail.bytes().any(|byte| byte != b'\n')) {
            return Err(flow_invalid("original text contains unbound non-LF bytes"));
        }
        let mut records = 0usize;
        let mut run_fingerprints = Vec::new();
        run_fingerprints.try_reserve_exact(runs.len()).map_err(|_| flow_invalid("cannot allocate bounded run fingerprints"))?;
        for run in runs {
            run_fingerprints.push(flow_fingerprint(run, &mut records)?);
        }
        let mut original = String::new();
        original.try_reserve_exact(text.len()).map_err(|_| flow_invalid("cannot allocate bounded original text"))?;
        original.push_str(text);
        let flow = Self { text: original, run_ranges, run_fingerprints };
        flow.check_runs(runs)?;
        Ok(flow)
    }
}

/// Original text and exact source spans for measured lines, including wrapped lines.
/// Each run's spans concatenate to that run's text. Spaces removed by wrapping remain in
/// `text`, outside the spans. The spans stay in paint order, including bidirectional runs.
#[derive(Debug)]
pub struct PaperSourceFlow {
    text: String,
    run_spans: Vec<Vec<std::ops::Range<u32>>>,
    run_fingerprints: Vec<[u8; 32]>,
}

impl PaperSourceFlow {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn run_spans(&self) -> &[Vec<std::ops::Range<u32>>] {
        &self.run_spans
    }

    /// Check the exact painted records, without shaping or changing the original text.
    pub fn check_runs<'a>(&self, runs: impl IntoIterator<Item = &'a TextRun>) -> Result<()> {
        let mut count = 0usize;
        let mut records = 0usize;
        for run in runs {
            let spans = self.run_spans.get(count).ok_or_else(|| flow_invalid("more runs than the producer issued"))?;
            let fingerprint = self.run_fingerprints.get(count).ok_or_else(|| flow_invalid("missing producer fingerprint"))?;
            check_source_spans(&self.text, spans, &run.text)?;
            if &flow_fingerprint(run, &mut records)? != fingerprint {
                return Err(flow_invalid("a run differs from its producer-issued source binding"));
            }
            count += 1;
        }
        if count != self.run_spans.len() || count != self.run_fingerprints.len() {
            return Err(flow_invalid("fewer runs than the producer issued"));
        }
        Ok(())
    }

    fn issue(text: &str, runs: &[TextRun], run_spans: Vec<Vec<std::ops::Range<u32>>>, wrapped: bool) -> Result<Self> {
        if text.chars().take(MAX_TEXT_CHARS + 1).count() > MAX_TEXT_CHARS
            || text.len() > MAX_RUN_TEXT_BYTES
            || runs.len() > MAX_TEXT_CHARS
            || run_spans.len() != runs.len()
        {
            return Err(flow_invalid("original-text or run count exceeds its bound"));
        }
        let mut order = Vec::new();
        for (spans, run) in run_spans.iter().zip(runs) {
            check_source_spans(text, spans, &run.text)?;
            if spans.len() > text.len().saturating_sub(order.len()) {
                return Err(flow_invalid("source span count exceeds the original-text bound"));
            }
            order.try_reserve(spans.len()).map_err(|_| flow_invalid("cannot allocate bounded source spans"))?;
            order.extend(spans.iter());
        }
        order.sort_unstable_by_key(|span| (span.start, span.end));
        let gap = |s: &str| s.bytes().all(|b| b == b'\n' || (wrapped && b == b' '));
        let mut end = 0usize;
        for span in order {
            let omitted = text.get(end..span.start as usize).ok_or_else(|| flow_invalid("overlapping source spans"))?;
            if !gap(omitted) {
                return Err(flow_invalid("source spans omit bytes other than line breaks or wrapped spaces"));
            }
            end = span.end as usize;
        }
        if text.get(end..).is_none_or(|tail| !gap(tail)) {
            return Err(flow_invalid("original text contains unbound non-whitespace bytes"));
        }
        let mut records = 0usize;
        let run_fingerprints = runs.iter().map(|run| flow_fingerprint(run, &mut records)).collect::<Result<Vec<_>>>()?;
        let flow = Self { text: text.to_string(), run_spans, run_fingerprints };
        flow.check_runs(runs)?;
        Ok(flow)
    }
}

fn check_source_spans(source: &str, spans: &[std::ops::Range<u32>], text: &str) -> Result<()> {
    if spans.is_empty() || spans.len() > source.len() {
        return Err(flow_invalid("empty or overlong source-span list"));
    }
    let mut offset = 0usize;
    let mut end = 0u32;
    for span in spans {
        let piece = source.get(span.start as usize..span.end as usize).ok_or_else(|| flow_invalid("invalid UTF-8 source span"))?;
        if span.start < end || span.start >= span.end || piece.contains('\n') {
            return Err(flow_invalid("source spans are not ordered nonempty text"));
        }
        let next = offset.checked_add(piece.len()).ok_or_else(|| flow_invalid("source-span length overflow"))?;
        if text.get(offset..next) != Some(piece) {
            return Err(flow_invalid("source spans do not spell the painted run"));
        }
        offset = next;
        end = span.end;
    }
    if offset != text.len() {
        return Err(flow_invalid("source spans do not cover the painted run"));
    }
    Ok(())
}

fn source_byte_spans(bytes: &[usize]) -> Result<Vec<std::ops::Range<u32>>> {
    let mut spans: Vec<std::ops::Range<u32>> = Vec::new();
    for &byte in bytes {
        let start = u32::try_from(byte).map_err(|_| flow_invalid("source byte exceeds u32"))?;
        let end = start.checked_add(1).ok_or_else(|| flow_invalid("source byte overflow"))?;
        match spans.last_mut() {
            Some(span) if span.end == start => span.end = end,
            _ => spans.push(start..end),
        }
    }
    Ok(spans)
}

/// A producer result with source-flow information. Existing `paper_text` APIs keep their tuple
/// result and their `None` for empty lines; this additive API retains even all-LF logical text.
#[derive(Debug)]
pub struct FlowedPaperText<F = PaperTextFlow> {
    runs: Vec<TextRun>,
    fonts: Vec<Font>,
    flow: F,
}

impl<F> FlowedPaperText<F> {
    pub fn runs(&self) -> &[TextRun] {
        &self.runs
    }

    pub fn fonts(&self) -> &[Font] {
        &self.fonts
    }

    pub fn flow(&self) -> &F {
        &self.flow
    }

    pub fn into_parts(self) -> (Vec<TextRun>, Vec<Font>, F) {
        (self.runs, self.fonts, self.flow)
    }
}

fn flow_invalid(reason: &str) -> SketchError {
    SketchError::Invalid(format!("paper text source flow: {reason}"))
}

fn flow_fingerprint(run: &TextRun, records: &mut usize) -> Result<[u8; 32]> {
    use solidcraft_geom::paper::MAX_RECORDS;
    if run.glyphs.is_empty() || run.glyphs.len() > MAX_RUN_GLYPHS || run.text.len() > MAX_RUN_TEXT_BYTES || run.clusters.len() > run.glyphs.len() {
        return Err(flow_invalid("a run exceeds the paper record bounds"));
    }
    *records = records
        .checked_add(1)
        .and_then(|count| count.checked_add(run.glyphs.len()))
        .and_then(|count| count.checked_add(run.clusters.len()))
        .filter(|count| *count <= MAX_RECORDS)
        .ok_or_else(|| flow_invalid("aggregate source-flow records exceed the paper bound"))?;
    let mut hash = Sha256::new();
    hash.update(b"SolidCraft paper text source-flow run v1\0");
    hash.update(run.font);
    for value in [run.scale, run.origin.x, run.origin.y, run.angle, run.slant] {
        hash.update(value.to_bits().to_le_bytes());
    }
    hash.update([u8::from(run.rtl)]);
    hash.update((run.text.len() as u64).to_le_bytes());
    hash.update(run.text.as_bytes());
    hash.update((run.glyphs.len() as u64).to_le_bytes());
    for glyph in &run.glyphs {
        hash.update(glyph.id.to_le_bytes());
        for value in [glyph.x, glyph.rise, glyph.advance] {
            hash.update(value.to_bits().to_le_bytes());
        }
    }
    hash.update((run.clusters.len() as u64).to_le_bytes());
    for cluster in &run.clusters {
        for value in [cluster.glyphs.start, cluster.glyphs.end, cluster.text.start, cluster.text.end] {
            hash.update(value.to_le_bytes());
        }
    }
    Ok(hash.finalize().into())
}

/// `paper_text` with a producer-issued logical-source certificate beside its unchanged records.
#[allow(clippy::too_many_arguments)]
pub fn paper_text_with_flow(
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<FlowedPaperText> {
    paper_text_with_flow_in(&font_dirs(), text, family, language, at, height, angle, style)
}

/// `paper_text_with_flow` with the same explicit font folders as `paper_text_in`.
#[allow(clippy::too_many_arguments)]
pub fn paper_text_with_flow_in(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<FlowedPaperText> {
    set_text_with_flow(dirs, text, family, language, (at, height, angle), style, true)
}

/// The nonblocking source-flow producer; font-pending behavior is `paper_text_now`'s.
#[allow(clippy::too_many_arguments)]
pub fn paper_text_with_flow_now(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    at: Vec2,
    height: f64,
    angle: f64,
    style: &TextStyle,
) -> Result<FlowedPaperText> {
    set_text_with_flow(dirs, text, family, language, (at, height, angle), style, false)
}

fn set_text_with_flow(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    place: (Vec2, f64, f64),
    style: &TextStyle,
    wait: bool,
) -> Result<FlowedPaperText> {
    let (at, height, angle) = place;
    PaperFonts::in_dirs(dirs.to_vec(), family.unwrap_or_default(), language, wait).text_with_flow(text, at, height, angle, style)
}

/// A text measured for paper: the lines it is set in, each with its width (mm), and the distance
/// between their baselines, with its runs and fonts, so [`PaperLines::set`] only places them.
#[derive(Clone)]
pub struct PaperLines {
    /// Each line's text and its width (mm), top to bottom.
    pub lines: Vec<(String, f64)>,
    /// The distance between two lines' baselines (mm).
    pub pitch: f64,
    /// Each run with its line's start along and down from the first line's (mm, before turning).
    runs: Vec<((f64, f64), TextRun)>,
    /// Each font once, in order of id, holding the glyphs its runs place.
    fonts: Vec<Font>,
    /// Original bytes and each run's source spans, before placement changes its fingerprint.
    source: String,
    source_spans: Vec<Vec<std::ops::Range<u32>>>,
    wrapped: bool,
}

impl std::fmt::Debug for PaperLines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaperLines").field("lines", &self.lines).field("pitch", &self.pitch).finish_non_exhaustive()
    }
}

impl PaperLines {
    /// Place the measured lines and retain their exact logical source. Wrapped words keep
    /// separate source spans when wrapping removed spaces; no contiguous range is invented.
    pub fn set_with_flow(&self, at: Vec2, angle: f64) -> Result<FlowedPaperText<PaperSourceFlow>> {
        let (runs, fonts) = self.set(at, angle)?.unwrap_or_default();
        let flow = PaperSourceFlow::issue(&self.source, &runs, self.source_spans.clone(), self.wrapped)?;
        Ok(FlowedPaperText { runs, fonts, flow })
    }

    /// The lines on paper, the first line's baseline starting at `at` (sheet mm) and turned `angle`
    /// radians about it, each aligned on it as the style said: their runs, and the fonts they use
    /// (each once, in order of id, holding the glyphs its runs place); None when they set no glyph
    /// (empty lines only).
    pub fn set(&self, at: Vec2, angle: f64) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
        if !(angle.is_finite() && at.is_finite()) {
            return Err(SketchError::Invalid("the text's place and angle must be finite".into()));
        }
        if self.runs.is_empty() {
            return Ok(None);
        }
        let (sin, cos) = angle.det_sin_cos();
        let place = |((along, down), run): &((f64, f64), TextRun)| TextRun {
            origin: at + Vec2::new(along * cos + down * sin, along * sin - down * cos),
            angle,
            ..run.clone()
        };
        Ok(Some((self.runs.iter().map(place).collect(), self.fonts.clone())))
    }
}

/// `text` measured for paper in the font `family` (None or empty: the built-in font, as
/// [`paper_text`] chooses), in the drawing's `language`, at a capital height of `height` mm, set in
/// `style` (which follows no path on paper): broken at each line break, and with `wrap` (a width,
/// mm) also between words, each line holding as many of its words as fit. Words are the text
/// between spaces, put back one space apart on a wrapped line. A word is never cut, so a line of
/// one word may be wider than `wrap`. Fonts to fall back to are searched for here.
pub fn paper_lines(text: &str, family: Option<&str>, language: &str, height: f64, wrap: Option<f64>, style: &TextStyle) -> Result<PaperLines> {
    paper_lines_in(&font_dirs(), text, family, language, height, wrap, style)
}

/// [`paper_lines`] with the fonts installed in `dirs`.
pub fn paper_lines_in(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    style: &TextStyle,
) -> Result<PaperLines> {
    measure(dirs, text, family, language, height, wrap.map(Wrap::Words), style, true)
}

/// [`paper_lines_in`] for the window's thread, as [`paper_text_now`] is [`paper_text_in`]'s: it refuses
/// with [`SketchError::FontPending`] until the search for fonts to fall back to has answered.
pub fn paper_lines_now(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    style: &TextStyle,
) -> Result<PaperLines> {
    measure(dirs, text, family, language, height, wrap.map(Wrap::Words), style, false)
}

/// A drawing's lettering for its sheet's texts: the font `family` (empty: the built-in font) and
/// `language`, with the font folders listed once. `wait`: fonts to fall back to are searched for
/// where a text is set (an export, `drawing.inspect`); else the search's thread is asked, for the
/// window's sheet, as [`paper_text_now`] does. The one place a sheet's text chooses its way in.
pub struct PaperFonts {
    family: String,
    language: String,
    dirs: Vec<PathBuf>,
    wait: bool,
}

impl PaperFonts {
    pub fn new(family: &str, language: &str, wait: bool) -> PaperFonts {
        PaperFonts::in_dirs(font_dirs(), family, language, wait)
    }

    /// [`PaperFonts::new`] with the fonts installed in `dirs`.
    pub fn in_dirs(dirs: Vec<PathBuf>, family: &str, language: &str, wait: bool) -> PaperFonts {
        PaperFonts { family: family.to_string(), language: language.to_string(), dirs, wait }
    }

    /// `text` measured as [`paper_lines`] measures it.
    pub fn lines(&self, text: &str, height: f64, wrap: Option<f64>, style: &TextStyle) -> Result<PaperLines> {
        measure(&self.dirs, text, Some(&self.family), &self.language, height, wrap.map(Wrap::Words), style, self.wait)
    }

    /// `text` on rows at most `width` wide, as [`Self::lines`] breaks it and also between two characters of
    /// Chinese or Japanese, which have no spaces ([`breaks_between`]). A title block's rule (#22084): notes and
    /// tables break between words only, as the releases before did. Its time follows the text's length, where
    /// [`Self::lines`]' follows the square of a row's.
    pub fn rows(&self, text: &str, height: f64, width: f64, style: &TextStyle) -> Result<PaperLines> {
        measure(&self.dirs, text, Some(&self.family), &self.language, height, Some(Wrap::Characters(width)), style, self.wait)
    }

    /// Unwrapped text with its original source, using this sheet's font-waiting rule.
    /// For wrapped text, use [`Self::lines`] and [`PaperLines::set_with_flow`].
    pub fn text_with_flow(&self, text: &str, at: Vec2, height: f64, angle: f64, style: &TextStyle) -> Result<FlowedPaperText> {
        // A flow binds its text to one run's bytes: it keeps a sketch text's bound.
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(SketchError::TooLarge);
        }
        let measured = self.lines(text, height, None, style)?;
        let (runs, fonts) = measured.set(at, angle)?.unwrap_or_default();
        let ranges = measured
            .source_spans
            .iter()
            .map(|spans| match spans.as_slice() {
                [range] => Ok(range.clone()),
                _ => Err(flow_invalid("an unwrapped run needs one exact source range")),
            })
            .collect::<Result<Vec<_>>>()?;
        let flow = PaperTextFlow::issue(text, &runs, ranges)?;
        Ok(FlowedPaperText { runs, fonts, flow })
    }

    /// `text` set as [`paper_text`] sets it.
    pub fn text(&self, text: &str, at: Vec2, height: f64, angle: f64, style: &TextStyle) -> Result<Option<(Vec<TextRun>, Vec<Font>)>> {
        set_text(&self.dirs, text, Some(&self.family), &self.language, (at, height, angle), style, self.wait)
    }
}

/// What became of a text set on a sheet: set; pending until the search for a font to fall back to
/// answers (the window's sheet only); or refused, with why.
#[derive(Debug)]
pub enum Outcome<T> {
    Set(T),
    Pending,
    Refused(String),
}

impl<T> From<Result<T>> for Outcome<T> {
    fn from(set: Result<T>) -> Outcome<T> {
        match set {
            Ok(set) => Outcome::Set(set),
            Err(SketchError::FontPending) => Outcome::Pending,
            Err(why) => Outcome::Refused(why.to_string()),
        }
    }
}

/// Where [`measure`] breaks a paragraph wider than a width, in millimetres.
#[derive(Clone, Copy)]
enum Wrap {
    /// Between words ([`paper_lines`]).
    Words(f64),
    /// Between words, and between characters of Chinese and Japanese ([`PaperFonts::rows`]).
    Characters(f64),
}

/// Whether a row may end after `before` and the next start with `after`, with no space between them: where
/// one of the two is Chinese or Japanese, but never before a closing mark, a small kana or a sign that belongs
/// to what it follows, nor after an opening mark. The same marks as the window's own text has (egui's
/// `is_cjk_break_allowed`). Korean has spaces. Lao has none and would need a dictionary: it breaks at the
/// spaces it has.
fn breaks_between(before: char, after: char) -> bool {
    let wide = |c: char| {
        matches!(c, '\u{3000}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}' | '\u{FF01}'..='\u{FF9F}' | '\u{20000}'..='\u{3FFFF}')
    };
    const NEVER_FIRST: &str = concat!(
        ")]}｝〕〉》」』】〙〗〟'\"｠»›’”、。，．・：；？！･､｡｣:;,.?!‼⁇⁈⁉…‥—–‐゠〜～-/／％%‰℃°′″ー々〻ヽヾゝゞ",
        "ァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿｧｨｩｪｫｬｭｮｯｰﾞﾟ",
        "）］\u{3000}\u{3099}\u{309A}\u{A0}\u{202F}\u{2060}\u{200D}"
    );
    const NEVER_LAST: &str = "([{｛〔〈《「『【〘〖〝｟«‹‘“（［｢¥￥$＄£￡€№\u{A0}\u{202F}\u{2060}\u{200D}";
    // A mark on the letter before it stays there: combining marks, and what chooses a letter's form.
    let joins = matches!(after, '\u{300}'..='\u{36F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}');
    (wide(before) || wide(after)) && !joins && !NEVER_FIRST.contains(after) && !NEVER_LAST.contains(before)
}

/// `paragraph`'s pieces that stay whole on a row, by `wrap`: each one's bytes in it, and whether a space
/// comes before it.
fn pieces(paragraph: &str, wrap: Wrap) -> Vec<(Range<usize>, bool)> {
    let mut pieces = Vec::new();
    let mut offset = 0usize;
    for word in paragraph.split(' ') {
        let (mut start, mut spaced) = (offset, true);
        offset += word.len() + 1;
        if matches!(wrap, Wrap::Characters(_)) {
            let mut last = None;
            for (at, c) in word.char_indices() {
                if last.is_some_and(|last| breaks_between(last, c)) {
                    pieces.push((start..offset - word.len() - 1 + at, spaced));
                    (start, spaced) = (offset - word.len() - 1 + at, false);
                }
                last = Some(c);
            }
        }
        if !word.is_empty() {
            pieces.push((start..offset - 1, spaced));
        }
    }
    pieces
}

#[allow(clippy::too_many_arguments)]
fn measure(
    dirs: &[PathBuf],
    text: &str,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<Wrap>,
    style: &TextStyle,
    wait: bool,
) -> Result<PaperLines> {
    if text.chars().count() > MAX_PAPER_TEXT_CHARS {
        return Err(SketchError::Invalid(format!("a text on paper is at most {MAX_PAPER_TEXT_CHARS} characters")));
    }
    check_height(height)?;
    check_spacing(style)?;
    if style.path.is_some() {
        return Err(SketchError::Invalid("text on paper follows no path".into()));
    }
    if style.width_factor != 1.0 {
        return Err(SketchError::Invalid("text on paper keeps the font's own letter widths".into()));
    }
    if wrap.is_some_and(|(Wrap::Words(w) | Wrap::Characters(w))| !w.is_finite()) {
        return Err(SketchError::Invalid("a width to wrap text to must be finite".into()));
    }
    let (data, font, family) = paper_face(dirs, family, style.bold, style.italic)?;
    let mut metrics = TextMetrics::new(&data, style)?;
    metrics.on_paper = true;
    let (k, pitch) = (metrics.scale(height)?, metrics.line_pitch(height)?);
    // The fonts this text falls back to, and which sets each character its own font lacks.
    let lacking: BTreeSet<char> = text.split('\n').flat_map(|line| metrics.missing(line)).collect();
    let (others, found) = fallback_faces(dirs, language, text, &lacking, style, wait)?;
    let mut faces = vec![&metrics];
    let mut other_metrics = others.iter().map(|(data, _)| TextMetrics::new(data, style)).collect::<Result<Vec<_>>>()?;
    for metrics in &mut other_metrics {
        metrics.on_paper = true;
    }
    faces.extend(&other_metrics);
    let mut records: Vec<Font> = std::iter::once(font).chain(others.iter().map(|(_, font)| font.clone())).collect();
    // Every font takes the same em size.
    let own_em = f64::from(records[0].units_per_em);
    let scales: Vec<f64> = records.iter().map(|font| k * own_em / f64::from(font.units_per_em)).collect();
    let lang = (!language.is_empty()).then_some(language);
    let lay = |line: &str| {
        if metrics.missing(line).is_empty() {
            Ok(metrics.laid_out_with_language(line, k, lang))
        } else {
            mixed_line(line, &faces, &found, &scales, language, &family, dirs.is_empty())
        }
    };
    // Each painted byte names its original byte. A wrapped separator uses the first
    // original space after the preceding word; other removed spaces remain source gaps.
    let mut laid: Vec<(String, LaidLine, Vec<usize>)> = Vec::new();
    let mut paragraph_start = 0usize;
    for paragraph in text.split('\n') {
        let base = paragraph_start;
        paragraph_start += paragraph.len() + 1;
        let Some(wrap) = wrap else {
            laid.push((paragraph.to_string(), lay(paragraph)?, (base..base + paragraph.len()).collect()));
            continue;
        };
        let pieces = pieces(paragraph, wrap);
        if pieces.is_empty() {
            laid.push((String::new(), lay("")?, Vec::new()));
            continue;
        }
        // A row of these pieces: its text, one space for each run of them, and its original bytes.
        let row = |row: &[(Range<usize>, bool)]| -> Result<(String, LaidLine, Vec<usize>)> {
            let (mut line, mut bytes) = (String::new(), Vec::<usize>::new());
            for (piece, spaced) in row {
                if let (true, Some(last)) = (*spaced, bytes.last().copied()) {
                    line.push(' ');
                    bytes.push(last + 1);
                }
                line.push_str(paragraph.get(piece.clone()).ok_or_else(|| flow_invalid("missing wrapped word"))?);
                bytes.extend(base + piece.start..base + piece.end);
            }
            let set = lay(&line)?;
            Ok((line, set, bytes))
        };
        let mut rest = pieces.as_slice();
        // How many pieces the row before took: the next one's likely number.
        let mut likely = 1usize;
        while !rest.is_empty() {
            let (count, set) = match wrap {
                Wrap::Words(width) => longest_by_one(rest.len(), |count| row(&rest[..count]), |set| set.1.width <= width)?,
                Wrap::Characters(width) => longest_by_halves(rest.len(), likely, |count| row(&rest[..count]), |set| set.1.width <= width)?,
            };
            laid.push(set);
            (rest, likely) = (&rest[count..], count);
        }
    }
    let lean = SLANT_DEG.to_radians().det_tan();
    let mut placed: Vec<(usize, (f64, f64), TextRun)> = Vec::new();
    let mut source_spans = Vec::new();
    for (row, (line, laid, source)) in laid.iter().enumerate() {
        // The line's start: along the baseline by its alignment, then down a pitch a row.
        let start = (style.align.start(laid.width), row as f64 * pitch);
        for run in laid.runs.iter().filter(|run| !run.glyphs.is_empty()) {
            let bytes = source.get(run.text.clone()).ok_or_else(|| flow_invalid("run text is outside its measured line"))?;
            let (glyphs, text, clusters) = run_records(laid, run, line)?;
            let record = records.get(run.face).ok_or_else(|| SketchError::Invalid("a run in a font it wasn't given".into()))?;
            let slant = if style.italic && !record.metrics.flags.italic { lean } else { 0.0 };
            // Placed by `PaperLines::set`.
            let origin = Vec2::new(0.0, 0.0);
            let run_record = TextRun { font: record.id, scale: scales[run.face], origin, angle: 0.0, slant, glyphs, text, clusters, rtl: run.rtl };
            for (range, part) in split_run(run_record)? {
                let part_bytes = bytes.get(range).ok_or_else(|| flow_invalid("split run text is outside its measured run"))?;
                source_spans.push(source_byte_spans(part_bytes)?);
                placed.push((run.face, start, part));
            }
        }
    }
    for (face, _, run) in &placed {
        let (record, metrics) = (&mut records[*face], faces[*face]);
        for g in &run.glyphs {
            let id = ttf_parser::GlyphId(g.id);
            record.glyphs.entry(g.id).or_insert_with(|| FontGlyph { advance: metrics.advance(id), outline: outline(metrics, id) });
        }
    }
    // Each font once, in order of id; only those a run uses.
    let mut fonts = BTreeMap::new();
    for record in records.into_iter().filter(|record| !record.glyphs.is_empty()) {
        fonts.entry(record.id).or_insert(record);
    }
    let lines = laid.iter().map(|(line, laid, _)| (line.clone(), laid.width)).collect();
    let runs = placed.into_iter().map(|(_, start, run)| (start, run)).collect();
    Ok(PaperLines { lines, pitch, runs, fonts: fonts.into_values().collect(), source: text.to_string(), source_spans, wrapped: wrap.is_some() })
}

/// The first of 1, 2, 3… up to `most` pieces, at least 1, whose next one doesn't `fit`, with what `set` makes
/// of it: the rule rows had before there was another, one word more at a time.
fn longest_by_one<T>(most: usize, set: impl Fn(usize) -> Result<T>, fits: impl Fn(&T) -> bool) -> Result<(usize, T)> {
    let mut best = (1, set(1)?);
    while best.0 < most {
        let next = set(best.0 + 1)?;
        if !fits(&next) {
            break;
        }
        best = (best.0 + 1, next);
    }
    Ok(best)
}

/// As many pieces up to `most`, at least 1, as `fit`, with what `set` makes of them: from the `likely` number up
/// in steps that double, then by halves. As more pieces are wider, that is the most that fit.
fn longest_by_halves<T>(most: usize, likely: usize, set: impl Fn(usize) -> Result<T>, fits: impl Fn(&T) -> bool) -> Result<(usize, T)> {
    let mut best = (1, set(1)?);
    if best.0 == most || !fits(&best.1) {
        return Ok(best);
    }
    // The fewest that are known not to fit.
    let mut over = most + 1;
    let mut next = likely.clamp(2, most);
    let mut step = 1;
    while best.0 + 1 < over {
        let tried = set(next)?;
        if fits(&tried) {
            best = (next, tried);
        } else {
            over = next;
        }
        next = if over > most { (best.0 + step).min(most) } else { best.0 + (over - best.0) / 2 };
        step *= 2;
    }
    Ok(best)
}

/// The fonts `lacking` falls back to, each with its record, and the font (by its place among
/// them, counting the text's own as 0) that sets each character; a character no font has isn't
/// there. Refused with [`SketchError::FontPending`] while they are being looked for, unless `wait`.
fn fallback_faces(
    dirs: &[PathBuf],
    language: &str,
    text: &str,
    lacking: &BTreeSet<char>,
    style: &TextStyle,
    wait: bool,
) -> Result<(Vec<(FontData, Font)>, HashMap<char, usize>)> {
    let (mut others, mut found) = (Vec::new(), HashMap::new());
    if lacking.is_empty() {
        return Ok((others, found));
    }
    let han = Han::of(language, text);
    // A diameter dimension can be set immediately, even before the system font search runs.
    let search = lacking.iter().copied().filter(|ch| *ch != '⌀');
    let queries: Vec<Query> = search.clone().map(|ch| Query::new(dirs, han, style.bold, style.italic, ch)).collect();
    let answers = fallback::answers(&queries, wait).ok_or(SketchError::FontPending)?;
    let mut places: HashMap<(PathBuf, u32), usize> = HashMap::new();
    for (ch, answer) in search.zip(answers) {
        let Some(key) = answer else { continue };
        let place = match places.get(&key) {
            Some(place) => *place,
            None => {
                // A face that can't be set on paper sets nothing: its characters are refused by name.
                let Some(face) = face_at(&key.0, key.1).map(regular).and_then(|data| admitted(&data).ok().map(|font| (data, font))) else { continue };
                others.push(face);
                places.insert(key, others.len());
                others.len()
            }
        };
        found.insert(ch, place);
    }
    // Keep any font the drawing already uses for the other hole callout symbols.
    if DRAWING_SYMBOLS.iter().any(|ch| lacking.contains(ch) && !found.contains_key(ch)) {
        let data = drawing_symbols();
        let font = DRAWING_SYMBOLS_ON_PAPER
            .get_or_init(|| admit(&data))
            .as_ref()
            .map_err(|e| SketchError::Invalid(format!("the drawing symbol font can't be set on paper: {e}")))?;
        others.push((data, font.clone()));
        for ch in DRAWING_SYMBOLS {
            if lacking.contains(&ch) {
                found.entry(ch).or_insert(others.len());
            }
        }
    }
    Ok((others, found))
}

/// A line some of whose characters its own font lacks: its runs split by direction, then by font.
fn mixed_line(
    line: &str,
    faces: &[&TextMetrics],
    found: &HashMap<char, usize>,
    scales: &[f64],
    language: &str,
    family: &str,
    on_the_web: bool,
) -> Result<LaidLine> {
    crate::text::mixed_line(line, faces, found, scales, Some(language), true).map_err(|err| match err {
        MixedLineError::Missing(missing) => {
            let chars: String = missing.iter().map(|c| format!(" {c:?}")).collect();
            let web = if on_the_web { format!(": {}", fallback::WEB_COVERS) } else { String::new() };
            SketchError::Invalid(format!("the font {family} has no glyph for{chars}, and no other font here has one{web}"))
        }
        MixedLineError::Unshapable => SketchError::Invalid("a run of text the font can't shape".into()),
    })
}

/// What `texts` fall back to, for a drawing's status ("Hebrew set in Liberation Sans", "Han set in
/// Yu Gothic for Japanese"), sorted, from the answers the search has given: this looks for no font.
pub fn paper_fallback_notes<'t>(dirs: &[PathBuf], family: &str, language: &str, texts: impl IntoIterator<Item = &'t str>) -> Vec<String> {
    let Ok((data, _, _)) = paper_face(dirs, Some(family), false, false) else { return Vec::new() };
    let Ok(metrics) = TextMetrics::new(&data, &TextStyle::default()) else { return Vec::new() };
    let mut notes = BTreeSet::new();
    for text in texts {
        let han = Han::of(language, text);
        for ch in text.split('\n').flat_map(|line| metrics.missing(line)) {
            let Some((path, index)) = fallback::answered(&Query::new(dirs, han, false, false, ch)) else { continue };
            let Some(name) = face_at(&path, index).as_ref().and_then(face_family) else { continue };
            notes.insert(match fallback::script_name(ch, han) {
                (script, Some(language)) => format!("{script} set in {name} for {language}"),
                (script, None) => format!("{script} set in {name}"),
            });
        }
    }
    notes.into_iter().collect()
}

/// Admits the face `index` of the file at `path`, the search's last step, so the window finds it done.
pub(crate) fn warm(path: &Path, index: u32) {
    if let Some(data) = face_at(path, index).map(regular) {
        let _ = admitted(&data);
    }
}

/// One run of a laid-out line as the scene records it: its glyphs, its text, and its clusters, each
/// the glyphs that start at one place in the text and the text up to the next place a glyph starts
/// (or the run's end), so they work out alike forwards and backwards.
fn run_records(laid: &LaidLine, run: &Run, line: &str) -> Result<(Vec<PlacedGlyph>, String, Vec<Cluster>)> {
    let invalid = || SketchError::Invalid("a run of text the paper can't hold".into());
    let glyphs = laid.glyphs.get(run.glyphs.clone()).ok_or_else(invalid)?;
    let text = line.get(run.text.clone()).ok_or_else(invalid)?;
    let mut starts: Vec<usize> = glyphs.iter().map(|g| g.cluster).collect();
    starts.sort_unstable();
    starts.dedup();
    let index = |v: usize| u32::try_from(v).map_err(|_| invalid());
    let mut clusters = Vec::new();
    let mut first = 0;
    for (i, g) in glyphs.iter().enumerate() {
        if glyphs.get(i + 1).is_some_and(|next| next.cluster == g.cluster) {
            continue;
        }
        let end = starts.get(starts.partition_point(|&start| start <= g.cluster)).copied().unwrap_or(run.text.end);
        let (t0, t1) = (g.cluster.checked_sub(run.text.start).ok_or_else(invalid)?, end - run.text.start);
        clusters.push(Cluster { glyphs: index(first)?..index(i + 1)?, text: index(t0)?..index(t1)? });
        first = i + 1;
    }
    let placed = glyphs.iter().map(|g| PlacedGlyph { id: g.id.0, x: g.x, rise: g.rise, advance: g.advance }).collect();
    Ok((placed, text.to_string(), clusters))
}

/// Split a shaped run in paint order at whole clusters. Every piece shares the original baseline
/// and glyph positions. Return byte ranges in the original run for the source spans.
fn split_run(run: TextRun) -> Result<Vec<(Range<usize>, TextRun)>> {
    if run.glyphs.len() <= MAX_RUN_GLYPHS && run.text.len() <= MAX_RUN_TEXT_BYTES {
        return Ok(vec![(0..run.text.len(), run)]);
    }

    let invalid = || SketchError::Invalid("a run of text the paper can't hold".into());
    let mut parts = Vec::new();
    let mut remaining = run.clusters.as_slice();
    while let Some(first) = remaining.first() {
        let text_range = |last: &Cluster| first.text.start.min(last.text.start)..first.text.end.max(last.text.end);
        let glyph_range = |last: &Cluster| first.glyphs.start..last.glyphs.end;
        let count =
            remaining.iter().take_while(|last| glyph_range(last).len() <= MAX_RUN_GLYPHS && text_range(last).len() <= MAX_RUN_TEXT_BYTES).count();
        let (part, rest) = remaining.split_at(count);
        let last = part.last().ok_or_else(|| SketchError::Invalid("a text cluster exceeds the paper run size".into()))?;
        let glyph_range = glyph_range(last);
        let text_range = text_range(last);
        let glyphs = run.glyphs.get(glyph_range.start as usize..glyph_range.end as usize).ok_or_else(invalid)?.to_vec();
        let bytes = text_range.start as usize..text_range.end as usize;
        let text = run.text.get(bytes.clone()).ok_or_else(invalid)?.to_string();
        let clusters = part
            .iter()
            .map(|c| Cluster {
                glyphs: c.glyphs.start - glyph_range.start..c.glyphs.end - glyph_range.start,
                text: c.text.start - text_range.start..c.text.end - text_range.start,
            })
            .collect();
        parts.push((bytes, TextRun { glyphs, text, clusters, ..run }));
        remaining = rest;
    }
    if parts.iter().map(|(bytes, _)| bytes.len()).sum::<usize>() != run.text.len() {
        return Err(invalid());
    }
    Ok(parts)
}

/// The face a text in `family` is set in on paper, from the fonts of `dirs`, its record, and the
/// family it is: the built-in font for none, or for a family that isn't installed or can't be set on
/// paper ([`paper_font_note`] says which). Bold takes a bold face, and is refused without one.
fn paper_face(dirs: &[PathBuf], family: Option<&str>, bold: bool, italic: bool) -> Result<(FontData, Font, String)> {
    let name = family.map(str::trim).unwrap_or("");
    check_family(name)?;
    let (data, font, face_bold, name) = match installed_face(dirs, name, bold, italic) {
        Some(Ok((data, font, face_bold))) => (data, font, face_bold, name),
        _ => {
            let data = font_data(None)?;
            let font = admitted(&data).map_err(|e| SketchError::Invalid(format!("the built-in font can't be set on paper: {e}")))?;
            (data, font, false, DEFAULT_FONT_FAMILY)
        }
    };
    if bold && !face_bold {
        return Err(SketchError::Invalid(format!("the font {name} has no bold face")));
    }
    Ok((data, font, name.to_string()))
}

/// An installed family's face for paper, from `dirs`, with its record and whether it is bold, or
/// why it can't be used; None for the built-in font (no name, or its own).
fn installed_face(dirs: &[PathBuf], name: &str, bold: bool, italic: bool) -> Option<std::result::Result<(FontData, Font, bool), String>> {
    if name.is_empty() || normalize(name) == normalize(DEFAULT_FONT_FAMILY) {
        return None;
    }
    Some(match find_style_in(dirs, name, bold, italic) {
        Ok(Some((data, face_bold, _))) => {
            // A bold face, or the weight asked of a variable one, is kept.
            let data = if face_bold { data } else { regular(data) };
            admitted(&data).map(|font| (data, font, face_bold)).map_err(|e| format!("{name} can't be set on paper ({e})"))
        }
        Ok(None) => Err(format!("{name} isn't on this computer")),
        Err(e) => Err(format!("{name} can't be read ({e})")),
    })
}

/// `data` as paper sets it when nothing else chose its weight: a variable face at Regular. A face
/// has one weight on paper, so its admitted record goes by its file alone.
fn regular(mut data: FontData) -> FontData {
    if data.weight.is_none() {
        data.weight = variable_regular(&data);
    }
    data
}

/// Why text in `family` is set in the built-in font instead, from the fonts of `dirs`, for a
/// drawing's status ("Futura isn't on this computer: set in Liberation Sans"); None when the family
/// is set itself.
pub fn paper_font_note(dirs: &[PathBuf], family: &str) -> Option<String> {
    let reason = installed_face(dirs, family.trim(), false, false)?.err()?;
    Some(format!("{reason}: set in {DEFAULT_FONT_FAMILY}"))
}

/// A face's record for paper, admitted once (the module's notes), with no glyphs yet.
fn admitted(data: &FontData) -> std::result::Result<Font, String> {
    let key = (data.path().map(Path::to_path_buf), data.index);
    let mut table = ADMITTED.get_or_init(Default::default).lock().map_err(|_| "the table of fonts is unusable".to_string())?;
    if let Some(admitted) = table.get(&key) {
        return admitted.clone();
    }
    if table.len() >= MAX_ADMITTED {
        table.clear();
    }
    let admitted = admit(data);
    table.insert(key, admitted.clone());
    admitted
}

fn admit(data: &FontData) -> std::result::Result<Font, String> {
    let face = ttf_parser::Face::parse(data.bytes(), data.index).map_err(|e| e.to_string())?;
    let tables = face.tables();
    if tables.glyf.is_none() && tables.cff.is_none() && tables.cff2.is_none() {
        return Err("it has no outlines: a bitmap or colour font".into());
    }
    let id: [u8; 32] = Sha256::new().chain_update(data.bytes()).chain_update(data.index.to_le_bytes()).finalize().into();
    let metrics = TextMetrics::new(data, &TextStyle::default()).map_err(|e| e.to_string())?;
    // At most 70 % of 16384 units per em, or a table's own i16.
    let cap_height = metrics.cap().round() as i16;
    let fixed_pitch = if tables.post.is_some() { face.is_monospaced() } else { same_advances(&face) };
    let b = face.global_bounding_box();
    Ok(Font {
        id,
        bytes: Arc::from(data.bytes()),
        face: data.index,
        postscript_name: postscript_name(&face, &id),
        family: family(&face),
        embed: embed(&face),
        num_glyphs: face.number_of_glyphs(),
        units_per_em: face.units_per_em(),
        metrics: FontMetrics {
            ascent: face.ascender(),
            descent: face.descender(),
            cap_height,
            bbox: [b.x_min, b.y_min, b.x_max, b.y_max],
            italic_angle: f64::from(face.italic_angle()),
            flags: FontFlags { fixed_pitch, serif: serif(&face), italic: face.is_italic(), symbolic: false },
            stem_v: stem(&face, &metrics).unwrap_or_else(|| weight_stem(&face)),
        },
        glyphs: BTreeMap::new(),
    })
}

/// The face's PostScript name as a PDF takes it: what a PDF name can hold of its own, else of its
/// family and style, else `Font-` and the first 4 bytes of its id in hex.
fn postscript_name(face: &ttf_parser::Face, id: &[u8; 32]) -> String {
    use ttf_parser::name_id::{FAMILY, POST_SCRIPT_NAME, SUBFAMILY, TYPOGRAPHIC_FAMILY, TYPOGRAPHIC_SUBFAMILY};
    let name = |ids: &[u16]| name(face, ids);
    let held = |s: String| -> Option<String> {
        let kept: String = s.chars().filter(|c| is_postscript_char(*c)).take(MAX_POSTSCRIPT_NAME).collect();
        Some(kept.trim_matches('-').to_string()).filter(|n| !n.is_empty())
    };
    let made = || held(format!("{}-{}", name(&[TYPOGRAPHIC_FAMILY, FAMILY])?, name(&[TYPOGRAPHIC_SUBFAMILY, SUBFAMILY]).unwrap_or_default()));
    let hex: String = id.iter().take(4).map(|b| format!("{b:02X}")).collect();
    name(&[POST_SCRIPT_NAME]).and_then(held).or_else(made).unwrap_or_else(|| format!("Font-{hex}"))
}

/// The face's family as a reader that picks fonts by family names it: its typographic family, else
/// its family, without control characters and at most [`MAX_FONT_FAMILY`] characters; empty when it
/// has neither.
fn family(face: &ttf_parser::Face) -> String {
    use ttf_parser::name_id::{FAMILY, TYPOGRAPHIC_FAMILY};
    let named = name(face, &[TYPOGRAPHIC_FAMILY, FAMILY]).unwrap_or_default();
    named.trim().chars().filter(|c| !c.is_control()).take(MAX_FONT_FAMILY).collect()
}

/// The face's first name of the kinds `ids` lists, in that order, that reads as text.
fn name(face: &ttf_parser::Face, ids: &[u16]) -> Option<String> {
    ids.iter().find_map(|&want| face.names().into_iter().filter(|n| n.name_id == want).find_map(|n| n.to_string()))
}

/// How a PDF may carry the face: not at all when its licence restricts it (fsType 0x0002) or allows
/// only its bitmaps (0x0200), or its outlines are CFF2, which a PDF can't hold; whole when it may
/// not be subset (0x0100); else a subset.
fn embed(face: &ttf_parser::Face) -> Embed {
    let os2 = face.tables().os2;
    let restricted = os2.is_some_and(|t| matches!(t.permissions(), Some(ttf_parser::Permissions::Restricted)) || !t.is_outline_embedding_allowed());
    if restricted || face.tables().cff2.is_some() {
        Embed::Outlines
    } else if os2.is_some_and(|t| !t.is_subsetting_allowed()) {
        Embed::Whole
    } else {
        Embed::Subset
    }
}

/// Whether every glyph that advances advances alike: a fixed pitch, for a face with no `post`
/// table to say so.
fn same_advances(face: &ttf_parser::Face) -> bool {
    let mut advances = (0..face.number_of_glyphs()).filter_map(|g| face.glyph_hor_advance(ttf_parser::GlyphId(g))).filter(|a| *a > 0);
    advances.next().is_some_and(|first| advances.all(|a| a == first))
}

/// A stem width from the face's weight, for a face with no `l` or `I` to measure: a fifth of its
/// weight class per thousand units of em (80 for a regular weight).
fn weight_stem(face: &ttf_parser::Face) -> u16 {
    let per_em = f64::from(face.weight().to_number()) / 5.0 / 1000.0;
    (per_em * f64::from(face.units_per_em())).round().clamp(1.0, f64::from(u16::MAX)) as u16
}

/// Whether a face has serifs, by its OS/2 family class (the high byte of `sFamilyClass`, at byte
/// 30): classes 1 to 5 and 7 are serif ones.
fn serif(face: &ttf_parser::Face) -> bool {
    let os2 = face.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2"));
    os2.and_then(|table| table.get(30)).is_some_and(|class| matches!(class, 1..=5 | 7))
}

/// A glyph's outline as the scene holds it: closed loops, in font units.
fn outline(metrics: &TextMetrics, id: ttf_parser::GlyphId) -> Vec<Loop2> {
    metrics.outline(id).into_iter().map(|segs| Loop2 { segs }).collect()
}

/// The width of the face's upright stems, in font units: across its `l` (or `I`) halfway up, from
/// where the outline is first crossed to where it is crossed next, each piece walked in 16 steps.
fn stem(face: &ttf_parser::Face, metrics: &TextMetrics) -> Option<u16> {
    let id = ['l', 'I'].into_iter().find_map(|c| face.glyph_index(c))?;
    let b = face.glyph_bounding_box(id)?;
    let mid = (f64::from(b.y_min) + f64::from(b.y_max)) / 2.0;
    let mut xs = Vec::new();
    for seg in metrics.outline(id).iter().flatten() {
        let points: Vec<Vec2> = (0..=16).map(|i| seg.point_at(f64::from(i) / 16.0)).collect();
        for pair in points.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            if (p.y < mid) != (q.y < mid) {
                xs.push(p.x + (mid - p.y) / (q.y - p.y) * (q.x - p.x));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    let width = xs.get(1)? - xs.first()?;
    u16::try_from(width.round() as i64).ok().filter(|w| *w > 0)
}

#[cfg(test)]
#[path = "paper_text_tests.rs"]
mod tests;
