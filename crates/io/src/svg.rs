//! SVG (W3C SVG 1.1) geometry for sketches: `path` (all commands), `line`, `rect`, `circle`,
//! `ellipse`, `polyline`, `polygon` and `text`, with `transform`s on elements and groups. User
//! units are CSS pixels (1/96 in) unless the root's `width`/`height` carry units with a
//! `viewBox`; y is flipped so the drawing reads upright in the sketch. A shape the file draws
//! through a reference (a `use` element) is read where the reference stands (#15538).

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::curves::CubicStanding;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec2;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::sketch2d::{Geom2, MAX_DRAWING_BYTES, MAX_ENTITIES};
use crate::svg_fill::{self, FillRule};
use crate::{IoError, Result};
use solidcraft_values::Seg2;

const MAX_DEPTH: usize = 256;
/// The deepest chain of references (`use` inside `use`) read (#15538).
const MAX_USE_DEPTH: usize = 16;
/// Elements read while following references (#15538): a reference to a group that holds more
/// references draws the same element many times over.
const MAX_USE_WORK: usize = 4 * MAX_ENTITIES;
/// Bytes re-parsed while following `<use>` references (#21468): bounds repeated expansion of a
/// large referenced subtree or element with large attributes.
const MAX_USE_BYTES: usize = 4 * MAX_DRAWING_BYTES;
#[cfg(test)]
const PX_MM: f64 = 25.4 / SVG_DEFAULT_DPI;

/// The dots per inch an SVG's pixels are read at when nothing else is said: CSS's 96.
pub const SVG_DEFAULT_DPI: f64 = 96.0;

/// One pixel in millimetres at `dpi` dots per inch.
fn px_mm_at(dpi: f64) -> f64 {
    25.4 / dpi
}

/// Affine map [a c e; b d f].
#[derive(Clone, Copy, Debug)]
struct Tf([f64; 6]);

impl Tf {
    const ID: Tf = Tf([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn translate(x: f64, y: f64) -> Tf {
        Tf([1.0, 0.0, 0.0, 1.0, x, y])
    }
    fn scale(sx: f64, sy: f64) -> Tf {
        Tf([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }
    fn mul(self, o: Tf) -> Tf {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = o.0;
        Tf([a * a2 + c * b2, b * a2 + d * b2, a * c2 + c * d2, b * c2 + d * d2, a * e2 + c * f2 + e, b * e2 + d * f2 + f])
    }
    fn apply(self, p: Vec2) -> Vec2 {
        let [a, b, c, d, e, f] = self.0;
        Vec2::new(a * p.x + c * p.y + e, b * p.x + d * p.y + f)
    }
    fn vec(self, v: Vec2) -> Vec2 {
        let [a, b, c, d, ..] = self.0;
        Vec2::new(a * v.x + c * v.y, b * v.x + d * v.y)
    }
    /// Uniform scale (with any rotation or mirror) and its factor.
    fn uniform(self) -> Option<f64> {
        let (u, v) = (self.vec(Vec2::X), self.vec(Vec2::Y));
        ((u.len() - v.len()).abs() < 1e-9 * u.len().max(1e-12) && u.dot(v).abs() < 1e-9 * u.len2().max(1e-24)).then_some(u.len())
    }
    fn flips(self) -> bool {
        let [a, b, c, d, ..] = self.0;
        a * d - b * c < 0.0
    }
    fn is_finite(self) -> bool {
        self.0.iter().all(|x| x.is_finite())
    }
}

/// Every number of `g` is finite: a transform such as `scale(1e308)` can push a finite size in
/// the file past the range of `f64`, and an infinite curve must never reach a sketch.
fn geom_is_finite(g: &Geom2) -> bool {
    match g {
        Geom2::Point(p) => p.is_finite(),
        Geom2::Line(a, b) => a.is_finite() && b.is_finite(),
        Geom2::Circle(c, r) => c.is_finite() && r.is_finite(),
        Geom2::Arc { c, a, b } => c.is_finite() && a.is_finite() && b.is_finite(),
        Geom2::Ellipse { c, major, minor } => c.is_finite() && major.is_finite() && minor.is_finite(),
        Geom2::Spline { pts, .. } => pts.iter().all(|p| p.is_finite()),
        Geom2::Nurbs { pts, knots, weights, .. } => {
            pts.iter().all(|p| p.is_finite()) && knots.iter().all(|k| k.is_finite()) && weights.iter().all(|w| w.is_finite())
        }
        Geom2::Conic { a, apex, b, rho } => a.is_finite() && apex.is_finite() && b.is_finite() && rho.is_finite(),
        Geom2::Text { at, height, angle, .. } => at.is_finite() && height.is_finite() && angle.is_finite(),
    }
}

const OUT_OF_RANGE: &str = "SVG geometry is out of range: a transform or size scales a shape past the largest number SolidCraft can store";

fn numbers(s: &str) -> Vec<f64> {
    numbers_of(s, false)
}

/// The numbers in `s`. With `arc` they are the arguments of a path's arc command, where the
/// fourth and fifth of every seven are flags. The SVG path grammar makes a flag one character,
/// `0` or `1`, so nothing need separate it from what follows: `a9 9 0 11-18 0` is the radii 9
/// and 9, the rotation 0, the flags 1 and 1, then -18 and 0. Icon minifiers write arcs that way.
fn numbers_of(s: &str, arc: bool) -> Vec<f64> {
    // Numbers separated by commas/space, also "1-2" and "1.5.5" forms.
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && out.len() < 1_000_000 {
        while i < b.len() && !(b[i] == b'-' || b[i] == b'+' || b[i] == b'.' || b[i].is_ascii_digit()) {
            i += 1;
        }
        if arc
            && matches!(out.len() % 7, 3 | 4)
            && let Some(flag @ (b'0' | b'1')) = b.get(i).copied()
        {
            out.push(f64::from(flag - b'0'));
            i += 1;
            continue;
        }
        let st = i;
        let mut seen_dot = false;
        let mut seen_e = false;
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        while i < b.len() {
            let ch = b[i];
            if ch.is_ascii_digit() {
                i += 1;
            } else if ch == b'.' && !seen_dot && !seen_e {
                seen_dot = true;
                i += 1;
            } else if (ch == b'e' || ch == b'E') && !seen_e {
                seen_e = true;
                i += 1;
                if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if let Some(x) = s.get(st..i).and_then(|t| t.parse::<f64>().ok()).filter(|x| x.is_finite()) {
            out.push(x);
        } else if i == st {
            i += 1;
        }
    }
    out
}

fn parse_transform(s: &str) -> Tf {
    let mut t = Tf::ID;
    for part in s.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let n = numbers(args);
        let g = |i: usize, d: f64| n.get(i).copied().unwrap_or(d);
        let m = match name.trim().trim_start_matches(',').trim() {
            "matrix" if n.len() >= 6 => Tf([n[0], n[1], n[2], n[3], n[4], n[5]]),
            "translate" => Tf([1.0, 0.0, 0.0, 1.0, g(0, 0.0), g(1, 0.0)]),
            "scale" => Tf([g(0, 1.0), 0.0, 0.0, g(1, g(0, 1.0)), 0.0, 0.0]),
            "rotate" => {
                let (s, c) = g(0, 0.0).to_radians().det_sin_cos();
                let r = Tf([c, s, -s, c, 0.0, 0.0]);
                let (cx, cy) = (g(1, 0.0), g(2, 0.0));
                Tf([1.0, 0.0, 0.0, 1.0, cx, cy]).mul(r).mul(Tf([1.0, 0.0, 0.0, 1.0, -cx, -cy]))
            }
            "skewX" => Tf([1.0, 0.0, g(0, 0.0).to_radians().det_tan(), 1.0, 0.0, 0.0]),
            "skewY" => Tf([1.0, g(0, 0.0).to_radians().det_tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => Tf::ID,
        };
        t = t.mul(m);
    }
    t
}

/// The character a reference in a text stands for: a character reference (`&#65;`, `&#x41;`) or
/// one of XML's five named ones (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`). `None` for another
/// name: only a document type could say what it stands for, and that is not read.
fn reference_char(r: &BytesRef) -> Option<char> {
    if let Some(ch) = r.resolve_char_ref().ok()? {
        return Some(ch);
    }
    quick_xml::escape::resolve_predefined_entity(&r.decode().ok()?)?.chars().next()
}

/// The characters read so far for a `text` element.
#[derive(Default)]
struct TextRun {
    /// The characters, from the first one that is not space.
    characters: String,
}

impl TextRun {
    /// Add a piece of the element's character data. Space before the first other character is no
    /// part of the text and is not kept, so a run holds nothing until it has something to draw.
    fn add(&mut self, piece: &str) {
        if !self.characters.is_empty() || !piece.trim().is_empty() {
            self.characters.push_str(piece);
        }
    }
    /// Whether there is anything to draw yet.
    fn has_text(&self) -> bool {
        !self.characters.is_empty()
    }
}

fn attrs(e: &BytesStart) -> Vec<(String, String)> {
    e.attributes()
        .flatten()
        .map(|a| {
            let k = String::from_utf8_lossy(a.key.local_name().as_ref()).to_string();
            let v = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|v| v.to_string())
                .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).to_string());
            (k, v)
        })
        .collect()
}

fn attr<'a>(a: &'a [(String, String)], k: &str) -> Option<&'a str> {
    a.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

/// A length in user units (SVG 1.1, 7.10): a pixel is one user unit and each other unit is so
/// many pixels, so `10mm` is not 10 user units. A unit that is no fixed number of pixels (one
/// that depends on a font or on the window) is not read. `None` without a number.
fn user_units(v: &str, px_mm: f64) -> Option<f64> {
    let v = v.trim();
    let number = numbers(v).first().copied()?;
    // A plain number, or a number of pixels, is user units as it stands.
    if v.ends_with("px") || !v.ends_with(|c: char| c.is_ascii_alphabetic()) {
        return Some(number);
    }
    Some(length_mm(v, px_mm).map_or(number, |mm| mm / px_mm))
}

/// The coordinates and lengths an element gives, in user units: a length with a unit as that
/// many pixels ([`user_units`]), a percentage as that share of the viewport the element stands
/// in (SVG 1.1, 7.10). A percentage of a viewport whose size is not known is read as its number.
struct Lengths<'a> {
    /// The element's attributes.
    a: &'a [(String, String)],
    /// One pixel in millimetres.
    px_mm: f64,
    /// The viewport the element stands in.
    viewport: Viewport,
}

impl Lengths<'_> {
    /// A coordinate or length along x: a percentage is of the viewport's width.
    fn x(&self, k: &str) -> f64 {
        self.read(k, self.viewport.width)
    }
    /// A coordinate or length along y: a percentage is of the viewport's height.
    fn y(&self, k: &str) -> f64 {
        self.read(k, self.viewport.height)
    }
    /// A length along no axis (a circle's radius): a percentage is of the viewport's diagonal
    /// over the square root of two.
    fn r(&self, k: &str) -> f64 {
        self.read(k, self.viewport.width.zip(self.viewport.height).map(|(w, h)| Vec2::new(w, h).len() / std::f64::consts::SQRT_2))
    }
    fn read(&self, k: &str, whole: Option<f64>) -> f64 {
        let Some(v) = attr(self.a, k) else { return 0.0 };
        match (v.trim().strip_suffix('%'), whole) {
            (Some(percent), Some(whole)) => numbers(percent).first().map_or(0.0, |p| p / 100.0 * whole),
            _ => user_units(v, self.px_mm).unwrap_or(0.0),
        }
    }
}

/// Length with a unit, in millimetres (None without a unit or for %).
fn length_mm(s: &str, px_mm: f64) -> Option<f64> {
    let v = numbers(s).first().copied()?;
    let u = s.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E');
    Some(match u.trim() {
        "mm" => v,
        "cm" => v * 10.0,
        "in" => v * 25.4,
        "pt" => v * 25.4 / 72.0,
        "pc" => v * 25.4 / 6.0,
        "px" | "" => v * px_mm,
        _ => return None,
    })
}

struct Out {
    g: Vec<Geom2>,
    warnings: Vec<CurveWarning>,
    /// The filled paths that cross or touch themselves and come in as drawn (decision 62).
    fill_warnings: Vec<svg_fill::FillWarning>,
    /// The texts marked as fields: each one's place in `g` and its field's name.
    fields: Vec<(usize, String)>,
    /// Whether a text marked as a field is kept with no characters, as a template's blank to fill
    /// in: only [`read_svg_with_fields`] keeps one; any other reading draws no empty text.
    keep_empty_fields: bool,
    /// The `text` elements with characters after their first run, which are not read: the text is
    /// what comes before the first element in it, or else what that element holds.
    unread_runs: usize,
    /// The places in `g` of the arcs drawn clockwise (an arc is kept counter-clockwise, so it
    /// runs against the way its path does), for reading a path's fill (decision 62).
    clockwise: Vec<usize>,
    /// The drawn elements that hold no outlines and so are not drawn.
    left_out: SvgLeftOut,
}

/// What an SVG holds that is not outlines, and so is left out of the drawing: the drawn elements
/// (not those in `defs` or hidden) that the reading cannot turn into geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SvgLeftOut {
    /// `<image>` pictures.
    pub pictures: usize,
    /// `<use>` elements that point into another file, which are not followed.
    pub other_files: usize,
    /// `<use>` elements that point at an `id` the file does not hold.
    pub missing_ids: usize,
    /// `<switch>` elements with no child whose conditions hold (none in English), where the first
    /// child that draws something was used.
    pub switch_fallbacks: usize,
}

impl SvgLeftOut {
    /// One sentence for each kind of element left out (none when nothing was).
    pub fn warnings(self) -> Vec<String> {
        let mut out = Vec::new();
        if self.pictures > 0 {
            out.push(format!("{} <image> picture(s) are not outlines and were left out", self.pictures));
        }
        if self.other_files > 0 {
            out.push(format!("{} <use> element(s) point into another file, which is not followed, and were left out", self.other_files));
        }
        if self.missing_ids > 0 {
            out.push(format!("{} <use> element(s) point at an id the file does not hold and were left out", self.missing_ids));
        }
        if self.switch_fallbacks > 0 {
            out.push(format!("{} <switch> element(s) have no version in English, so the first one in each was used", self.switch_fallbacks));
        }
        out
    }
}

/// A cubic of an imported drawing that is kept as drawn although SolidCraft's curve check
/// refuses it (or could not check it), so a body made from it would fail: the reading warns
/// about it by name rather than refusing the file (#16190).
#[derive(Clone, Debug, PartialEq)]
pub struct CurveWarning {
    /// Its number among the drawing's imported curves and lines, from 1.
    pub number: usize,
    /// Its start, in the drawing's millimetres.
    pub from: Vec2,
    /// Its end, in the drawing's millimetres.
    pub to: Vec2,
    /// `None`: the check refuses it. `Some(why)`: the kernel could not check it.
    pub unchecked: Option<String>,
}

impl std::fmt::Display for CurveWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (n, a, b) = (self.number, self.from, self.to);
        write!(f, "curve {n} of the drawing, from ({:.4}, {:.4}) to ({:.4}, {:.4}) mm, ", a.x, a.y, b.x, b.y)?;
        match &self.unchecked {
            None => f.write_str(
                "bends too sharply or slows almost to a stop near an end: SolidCraft's curve check refuses it, so a body made from it will fail. Move its handles away from its ends, or draw it as a line",
            ),
            Some(why) => write!(f, "could not be checked: {why}"),
        }
    }
}

/// An SVG drawing's geometry and the warnings about curves kept as drawn ([`CurveWarning`]).
#[derive(Clone, Debug, Default)]
pub struct SvgDrawing {
    /// The geometry, in millimetres, y up.
    pub geometry: Vec<Geom2>,
    /// One warning for each cubic the curve check refuses or could not check, in order.
    pub warnings: Vec<CurveWarning>,
    /// What the file holds that is not outlines and was not drawn.
    pub left_out: SvgLeftOut,
    /// One warning for each filled path that crosses or touches itself, or may, and comes in as
    /// drawn because its filled shape could not be settled (decision 62), in order.
    pub fill_warnings: Vec<svg_fill::FillWarning>,
}

/// How an element paints the inside of its shapes, as it inherits it from the elements round it:
/// whether it fills them (`fill` not `none`) and by which rule (`fill-rule`).
#[derive(Clone, Copy, Debug)]
struct Paint {
    filled: bool,
    rule: FillRule,
}

impl Default for Paint {
    /// SVG's initial values: filled black, by the nonzero rule.
    fn default() -> Paint {
        Paint { filled: true, rule: FillRule::NonZero }
    }
}

impl Paint {
    /// The paint of an element with attributes `a` inside one painting with `parent`: its own
    /// `fill` and `fill-rule`, as presentation attributes and then in its `style` (which wins).
    fn of(a: &[(String, String)], parent: Paint) -> Paint {
        let mut p = parent;
        let mut set = |k: &str, v: &str| {
            let v = v.trim().trim_end_matches("!important").trim();
            if v.is_empty() || v.eq_ignore_ascii_case("inherit") {
                return;
            }
            if k.eq_ignore_ascii_case("fill") {
                p.filled = !v.eq_ignore_ascii_case("none");
            } else if k.eq_ignore_ascii_case("fill-rule") {
                if v.eq_ignore_ascii_case("evenodd") {
                    p.rule = FillRule::EvenOdd;
                } else if v.eq_ignore_ascii_case("nonzero") {
                    p.rule = FillRule::NonZero;
                }
            }
        };
        for k in ["fill", "fill-rule"] {
            if let Some(v) = attr(a, k) {
                set(k, v);
            }
        }
        if let Some(style) = attr(a, "style") {
            for (k, v) in style.split(';').filter_map(|d| d.split_once(':')) {
                set(k.trim(), v);
            }
        }
        p
    }
}

/// Where a piece of a path starts, as drawn (an arc from its first end).
fn start_of(g: &Geom2) -> Option<Vec2> {
    match g {
        Geom2::Line(a, _) | Geom2::Arc { a, .. } | Geom2::Conic { a, .. } => Some(*a),
        Geom2::Spline { pts, .. } => pts.first().copied(),
        _ => None,
    }
}

/// Where a shape's geometry starts in [`Out`]: its first piece and its first warning.
#[derive(Clone, Copy)]
struct Mark {
    geometry: usize,
    warnings: usize,
}

impl Out {
    fn mark(&self) -> Mark {
        Mark { geometry: self.g.len(), warnings: self.warnings.len() }
    }
    /// A filled shape drawn since `mark` whose outline crosses or touches itself is replaced by
    /// the outline of what its fill rule fills (decision 62, [`svg_fill`]): simple loops, its
    /// pieces cut exactly where they cross. A shape not filled and one that does not cross itself
    /// stay as drawn; so does one that crosses itself through a curve kept with a warning, or
    /// whose fill cannot be settled, with a warning ([`svg_fill::FillWarning`]).
    fn fill(&mut self, mark: Mark, paint: Paint) -> Result<()> {
        if !paint.filled {
            return Ok(());
        }
        let Some(drawn) = self.g.get(mark.geometry..) else { return Ok(()) };
        let Some(at) = drawn.first().and_then(start_of) else { return Ok(()) };
        let backwards: Vec<bool> = (mark.geometry..self.g.len()).map(|i| self.clockwise.contains(&i)).collect();
        let warn = |why| svg_fill::FillWarning { number: mark.geometry + 1, at, why };
        if self.warnings.len() != mark.warnings {
            match svg_fill::crosses_itself(drawn, &backwards) {
                Ok(false) => {}
                Ok(true) => self.fill_warnings.push(warn(svg_fill::FillUnsettled::CurveKept)),
                Err(why) => self.fill_warnings.push(warn(why)),
            }
            return Ok(());
        }
        let loops = match svg_fill::fill_of(drawn, &backwards, paint.rule) {
            svg_fill::Fill::AsDrawn => return Ok(()),
            svg_fill::Fill::Unsettled(why) => {
                self.fill_warnings.push(warn(why));
                return Ok(());
            }
            svg_fill::Fill::Loops(loops) => loops,
        };
        self.g.truncate(mark.geometry);
        self.clockwise.retain(|&i| i < mark.geometry);
        for piece in loops.into_iter().flatten() {
            let (from, to) = (piece.from, piece.to);
            match piece.seg {
                Seg2::Line { .. } => self.line(Tf::ID, from, to)?,
                Seg2::Cubic { p1, p2, .. } => self.cubic(Tf::ID, [from, p1, p2, to])?,
                Seg2::Conic { apex, w, .. } => self.push(Geom2::Conic { a: from, apex, b: to, rho: w / (1.0 + w) })?,
                Seg2::Arc { center, sweep, .. } => {
                    let (a, b) = if sweep > 0.0 { (from, to) } else { (to, from) };
                    self.push(Geom2::Arc { c: center, a, b })?;
                }
                Seg2::Bezier { .. } => {}
            }
        }
        Ok(())
    }
    fn push(&mut self, g: Geom2) -> Result<()> {
        if self.g.len() >= MAX_ENTITIES {
            return Err(IoError::Invalid(format!(
                "the drawing has more than {MAX_ENTITIES} elements (lines, arcs, shapes and texts): simplify it in its own program, or split it across files"
            )));
        }
        if !geom_is_finite(&g) {
            return Err(IoError::Invalid(OUT_OF_RANGE.into()));
        }
        self.g.push(g);
        Ok(())
    }
    /// Count a `switch` that ends, when it drew something with none of its children holding.
    fn count_fallback(&mut self, switch: &Switch) {
        if switch.fallback.is_some_and(|before| self.g.len() > before) {
            self.left_out.switch_fallbacks = self.left_out.switch_fallbacks.saturating_add(1);
        }
    }
    fn line(&mut self, t: Tf, a: Vec2, b: Vec2) -> Result<()> {
        let (a, b) = (t.apply(a), t.apply(b));
        if !(a.is_finite() && b.is_finite()) {
            // Checked before the length: the distance between infinite ends is NaN, which would
            // drop the line silently.
            return Err(IoError::Invalid(OUT_OF_RANGE.into()));
        }
        if a.dist(b) > 1e-12 { self.push(Geom2::Line(a, b)) } else { Ok(()) }
    }
    fn cubic(&mut self, t: Tf, p: [Vec2; 4]) -> Result<()> {
        let p = p.map(|q| t.apply(q));
        if !p.iter().all(|q| q.is_finite()) {
            return Err(IoError::Invalid(OUT_OF_RANGE.into()));
        }
        // Measured after the SVG transform: a cubic within the model's zone tolerance of its chord
        // is that line; one the kernel's curve check refuses is split exactly into pieces it keeps
        // (lines where a piece lies within the zone tolerance of its chord). Only a cubic that no
        // such split serves stays as drawn, with a warning naming it (#16190).
        let pieces = match solidcraft_kernel::curves::cubic_pieces(p.map(|q| [q.x, q.y, 0.0])) {
            Ok(pieces) => pieces,
            Err(e) => {
                let number = self.g.len() + 1;
                self.warnings.push(CurveWarning { number, from: p[0], to: p[3], unchecked: Some(e.to_string()) });
                return self.push(Geom2::Spline { pts: p.to_vec(), control: true, degree: 3 });
            }
        };
        for piece in pieces {
            let q = piece.points.map(|p| Vec2::new(p.x, p.y));
            match piece.standing {
                CubicStanding::Chord => self.line(Tf::ID, q[0], q[3])?,
                CubicStanding::Curve => self.push(Geom2::Spline { pts: q.to_vec(), control: true, degree: 3 })?,
                CubicStanding::Refused => {
                    let number = self.g.len() + 1;
                    self.warnings.push(CurveWarning { number, from: q[0], to: q[3], unchecked: None });
                    self.push(Geom2::Spline { pts: q.to_vec(), control: true, degree: 3 })?;
                }
            }
        }
        Ok(())
    }
    fn quad(&mut self, t: Tf, a: Vec2, c: Vec2, b: Vec2) -> Result<()> {
        let (a, c, b) = (t.apply(a), t.apply(c), t.apply(b));
        if (b - a).cross(c - a).abs() < 1e-12 { self.push(Geom2::Line(a, b)) } else { self.push(Geom2::Conic { a, apex: c, b, rho: 0.5 }) }
    }
    /// Counts `piece`, read in a `text` element whose text has already ended (`after` says so), as
    /// a run that is not read: once for the element, and only when it has something to draw.
    fn unread(&mut self, after: &mut Option<usize>, piece: &str) {
        if after.is_some() && !piece.trim().is_empty() {
            self.unread_runs = self.unread_runs.saturating_add(1);
            *after = None;
        }
    }
    /// The characters of a `text` element, drawn at `at` in its font size `h`: nothing when it
    /// has none. A text marked as a field is recorded under the field's name.
    fn text(&mut self, characters: &str, (t, at, h, field): (Tf, Vec2, f64, Option<String>)) -> Result<()> {
        let text = characters.trim();
        if text.is_empty() && !(self.keep_empty_fields && field.is_some()) {
            return Ok(());
        }
        // Text keeps its upright height: under a stretch (`preserveAspectRatio="none"`) or a
        // skew, the scale square to the baseline.
        let k = t
            .uniform()
            .unwrap_or_else(|| solidcraft_math::sketch::width_across(Vec2::ZERO, Vec2::from_angle(t.vec(Vec2::X).angle()), t.vec(Vec2::Y)).abs());
        self.push(Geom2::Text { text: text.to_string(), at: t.apply(at), height: h * 0.7 * k, angle: t.vec(Vec2::X).angle() })?;
        if let Some(field) = field {
            self.fields.push((self.g.len() - 1, field));
        }
        Ok(())
    }
    /// Ellipse `c + rx·cos t·u + ry·sin t·v` (u at angle `phi`) from `t0` sweeping `dt`.
    fn elliptic(&mut self, t: Tf, c: Vec2, rx: f64, ry: f64, phi: f64, t0: f64, dt: f64) -> Result<()> {
        let u = Vec2::from_angle(phi);
        let v = u.perp();
        let at = |a: f64| c + u * (rx * a.det_cos()) + v * (ry * a.det_sin());
        let circle = t.uniform().filter(|_| (rx - ry).abs() < 1e-9 * rx.max(ry));
        if let Some(k) = circle {
            let (p0, p1) = (t.apply(at(t0)), t.apply(at(t0 + dt)));
            let cc = t.apply(c);
            let ccw = (dt > 0.0) != t.flips();
            if dt.abs() >= std::f64::consts::TAU - 1e-9 {
                return self.push(Geom2::Circle(cc, rx * k));
            }
            if !ccw {
                self.clockwise.push(self.g.len());
            }
            return self.push(if ccw { Geom2::Arc { c: cc, a: p0, b: p1 } } else { Geom2::Arc { c: cc, a: p1, b: p0 } });
        }
        if dt.abs() >= std::f64::consts::TAU - 1e-9 {
            // Full ellipse: centre, major end, minor radius after the transform (affine images
            // of ellipses are ellipses; sample to find the axes).
            let pts: Vec<Vec2> = (0..720).map(|i| t.apply(at(i as f64 / 720.0 * std::f64::consts::TAU))).collect();
            let cc = t.apply(c);
            let (mut far, mut near) = (cc, f64::INFINITY);
            for q in &pts {
                if q.dist(cc) > far.dist(cc) {
                    far = *q;
                }
                near = near.min(q.dist(cc));
            }
            return self.push(Geom2::Ellipse { c: cc, major: far, minor: near });
        }
        // Elliptic arc: cubic Béziers of at most 90 degrees each.
        let n = ((dt.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).max(1);
        let h = dt / n as f64;
        let k = 4.0 / 3.0 * (h / 4.0).det_tan();
        let d = |a: f64| u * (-rx * a.det_sin()) + v * (ry * a.det_cos());
        for i in 0..n {
            let (a0, a1) = (t0 + h * i as f64, t0 + h * (i + 1) as f64);
            self.cubic(t, [at(a0), at(a0) + d(a0) * k, at(a1) - d(a1) * k, at(a1)])?;
        }
        Ok(())
    }
}

/// SVG endpoint arc → centre form (SVG 1.1 implementation notes F.6.5).
#[allow(clippy::too_many_arguments)]
fn arc_to(out: &mut Out, t: Tf, p0: Vec2, mut rx: f64, mut ry: f64, phi_deg: f64, large: bool, sweep: bool, p1: Vec2) -> Result<()> {
    if p0.dist(p1) < 1e-12 {
        return Ok(());
    }
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-12 || ry < 1e-12 {
        return out.line(t, p0, p1);
    }
    let phi = phi_deg.to_radians();
    let (s, c) = phi.det_sin_cos();
    let d = (p0 - p1) * 0.5;
    let x1 = Vec2::new(c * d.x + s * d.y, -s * d.x + c * d.y);
    let lam = (x1.x / rx).det_powi(2) + (x1.y / ry).det_powi(2);
    if lam > 1.0 {
        rx *= lam.sqrt();
        ry *= lam.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * x1.y * x1.y - ry * ry * x1.x * x1.x).max(0.0);
    let den = rx * rx * x1.y * x1.y + ry * ry * x1.x * x1.x;
    let mut co = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
    if large == sweep {
        co = -co;
    }
    let cx1 = Vec2::new(co * rx * x1.y / ry, -co * ry * x1.x / rx);
    let mid = (p0 + p1) * 0.5;
    let cc = Vec2::new(c * cx1.x - s * cx1.y, s * cx1.x + c * cx1.y) + mid;
    let ang = |u: Vec2, v: Vec2| u.cross(v).det_atan2(u.dot(v));
    let u = Vec2::new((x1.x - cx1.x) / rx, (x1.y - cx1.y) / ry);
    let v = Vec2::new((-x1.x - cx1.x) / rx, (-x1.y - cx1.y) / ry);
    let t0 = ang(Vec2::X, u);
    let mut dt = ang(u, v);
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    out.elliptic(t, cc, rx, ry, phi, t0, dt)
}

fn path(out: &mut Out, t: Tf, d: &str) -> Result<()> {
    // Tokenise into commands and their numbers.
    let mut cmds: Vec<(char, Vec<f64>)> = Vec::new();
    let mut cur: Option<(char, String)> = None;
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if let Some((c, s)) = cur.take() {
                cmds.push((c, numbers_of(&s, c.eq_ignore_ascii_case(&'a'))));
            }
            cur = Some((ch, String::new()));
        } else if let Some((_, s)) = cur.as_mut() {
            s.push(ch);
        }
    }
    if let Some((c, s)) = cur.take() {
        cmds.push((c, numbers_of(&s, c.eq_ignore_ascii_case(&'a'))));
    }
    let (mut p, mut start) = (Vec2::ZERO, Vec2::ZERO);
    let mut last_c: Option<Vec2> = None; // last cubic control (for S)
    let mut last_q: Option<Vec2> = None; // last quadratic control (for T)
    for (c, n) in cmds {
        let rel = c.is_ascii_lowercase();
        let base = |p: Vec2| if rel { p } else { Vec2::ZERO };
        let arity = match c.to_ascii_uppercase() {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            _ => 0,
        };
        if c.eq_ignore_ascii_case(&'Z') {
            out.line(t, p, start)?;
            p = start;
            last_c = None;
            last_q = None;
            continue;
        }
        if arity == 0 {
            continue;
        }
        for (k, a) in n.chunks(arity).enumerate() {
            if a.len() < arity {
                break;
            }
            let o = base(p);
            let v = |i: usize| Vec2::new(a[i], a[i + 1]) + o;
            match c.to_ascii_uppercase() {
                'M' => {
                    let q = v(0);
                    if k == 0 {
                        p = q;
                        start = q;
                    } else {
                        out.line(t, p, q)?;
                        p = q;
                    }
                    last_c = None;
                    last_q = None;
                }
                'L' => {
                    let q = v(0);
                    out.line(t, p, q)?;
                    p = q;
                    last_c = None;
                    last_q = None;
                }
                'H' => {
                    let q = Vec2::new(a[0] + if rel { p.x } else { 0.0 }, p.y);
                    out.line(t, p, q)?;
                    p = q;
                    last_c = None;
                    last_q = None;
                }
                'V' => {
                    let q = Vec2::new(p.x, a[0] + if rel { p.y } else { 0.0 });
                    out.line(t, p, q)?;
                    p = q;
                    last_c = None;
                    last_q = None;
                }
                'C' => {
                    let (c1, c2, q) = (v(0), v(2), v(4));
                    out.cubic(t, [p, c1, c2, q])?;
                    last_c = Some(c2);
                    last_q = None;
                    p = q;
                }
                'S' => {
                    let c1 = last_c.map(|lc| p * 2.0 - lc).unwrap_or(p);
                    let (c2, q) = (v(0), v(2));
                    out.cubic(t, [p, c1, c2, q])?;
                    last_c = Some(c2);
                    last_q = None;
                    p = q;
                }
                'Q' => {
                    let (c1, q) = (v(0), v(2));
                    out.quad(t, p, c1, q)?;
                    last_q = Some(c1);
                    last_c = None;
                    p = q;
                }
                'T' => {
                    let c1 = last_q.map(|lq| p * 2.0 - lq).unwrap_or(p);
                    let q = v(0);
                    out.quad(t, p, c1, q)?;
                    last_q = Some(c1);
                    last_c = None;
                    p = q;
                }
                'A' => {
                    let q = Vec2::new(a[5], a[6]) + o;
                    arc_to(out, t, p, a[0], a[1], a[2], a[3] != 0.0, a[4] != 0.0, q)?;
                    last_c = None;
                    last_q = None;
                    p = q;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn points_list(s: &str) -> Vec<Vec2> {
    numbers(s).chunks(2).filter(|c| c.len() == 2).map(|c| Vec2::new(c[0], c[1])).collect()
}

/// Whether an element is hidden with `display: none` (as an attribute or in `style`).
fn hidden(a: &[(String, String)]) -> bool {
    let none = |v: &str| v.trim().trim_end_matches("!important").trim().eq_ignore_ascii_case("none");
    attr(a, "display").is_some_and(none)
        || attr(a, "style")
            .is_some_and(|s| s.split(';').filter_map(|d| d.split_once(':')).any(|(k, v)| k.trim().eq_ignore_ascii_case("display") && none(v)))
}

/// Whether a child of a `switch` is one it chooses between: an element that draws, not a `title`,
/// a `desc` or the like.
fn switch_candidate(name: &str) -> bool {
    matches!(
        name,
        "a" | "circle"
            | "ellipse"
            | "foreignObject"
            | "g"
            | "image"
            | "line"
            | "path"
            | "polygon"
            | "polyline"
            | "rect"
            | "svg"
            | "switch"
            | "text"
            | "use"
    )
}

/// Whether the conditions of element `name` hold (SVG 1.1, 5.8.2), for a `switch` to choose it. A
/// `foreignObject` never does, whatever it states: the reader does not draw what it holds, and draw.io
/// writes each label as one, with the same words as a `text` after it. No extension is supported, so `requiredExtensions` (even an empty one) fails. `systemLanguage` holds
/// when it lists English, the one language the reader has; an empty list fails. `requiredFeatures`
/// always holds, as it does in SVG 2.
fn conditions_hold(name: &str, a: &[(String, String)]) -> bool {
    if name == "foreignObject" || attr(a, "requiredExtensions").is_some() {
        return false;
    }
    let Some(languages) = attr(a, "systemLanguage") else { return true };
    languages.split(',').map(str::trim).any(|tag| tag.eq_ignore_ascii_case("en") || tag.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("en-")))
}

/// The `switch` elements of a file none of whose children holds, each named by the byte its start
/// tag ends at. The scan stops where the reader would refuse the file.
fn unheld_switches(text: &str) -> HashSet<usize> {
    let mut unheld = HashSet::new();
    let mut rd = Reader::from_reader(text.as_bytes());
    let mut buf = Vec::new();
    // The elements that are open: a `switch` by its name here and whether a child of it holds.
    let mut open: Vec<Option<(usize, bool)>> = Vec::new();
    loop {
        let ev = rd.read_event_into(&mut buf);
        let at = rd.buffer_position() as usize;
        match &ev {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let name = e.local_name();
                let name = String::from_utf8_lossy(name.as_ref());
                if let Some(Some((_, holds))) = open.last_mut()
                    && !*holds
                    && switch_candidate(&name)
                {
                    *holds = conditions_hold(&name, &attrs(e));
                }
                if matches!(ev, Ok(Event::Start(_))) {
                    if open.len() > MAX_DEPTH {
                        break;
                    }
                    open.push((name == "switch").then_some((at, false)));
                }
            }
            Ok(Event::End(_)) => {
                if let Some(Some((from, false))) = open.pop() {
                    unheld.insert(from);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    unheld.extend(open.into_iter().flatten().filter(|(_, holds)| !holds).map(|(from, _)| from));
    unheld
}

/// What an element says of its own `visibility` (SVG 1.1, 11.5), as an attribute or in `style`
/// (a `style` declaration that is valid wins over the attribute): `Some(false)` for `hidden` and
/// `collapse`, `Some(true)` for `visible`, and `None` for `inherit` and anything else, which
/// leaves the value inherited from the parent. In `style` an `!important` declaration beats a
/// normal one, and of two of the same weight the later wins; an explicit `inherit` there is the
/// parent's value even where the attribute says otherwise.
fn own_visibility(a: &[(String, String)]) -> Option<bool> {
    // `None` for a value the property does not take (a declaration that is dropped).
    let value = |v: &str| match v.trim().to_ascii_lowercase().as_str() {
        "hidden" | "collapse" => Some(Some(false)),
        "visible" => Some(Some(true)),
        "inherit" => Some(None),
        _ => None,
    };
    let styled = attr(a, "style").and_then(|s| {
        let mut winner: Option<(bool, Option<bool>)> = None;
        for (_, v) in s.split(';').filter_map(|d| d.split_once(':')).filter(|(k, _)| k.trim().eq_ignore_ascii_case("visibility")) {
            let lower = v.trim().to_ascii_lowercase();
            let (word, important) = match lower.strip_suffix("!important") {
                Some(word) => (word, true),
                None => (lower.as_str(), false),
            };
            if let Some(read) = value(word)
                && winner.is_none_or(|(held, _)| important || !held)
            {
                winner = Some((important, read));
            }
        }
        winner.map(|(_, read)| read)
    });
    match styled {
        Some(read) => read,
        None => attr(a, "visibility").and_then(value).flatten(),
    }
}

/// The font size of a drawing that gives none, in user units: `medium` in the browsers.
const DEFAULT_FONT_SIZE: f64 = 16.0;

/// An element's font size in user units (SVG 1.1, 10.10), `parent` being the size it inherits: a
/// `font-size` declaration in `style` wins over the attribute, by the rules of [`own_visibility`].
/// One that can't be read is dropped, as a browser does.
fn font_size(a: &[(String, String)], px_mm: f64, parent: f64) -> f64 {
    let read = |v: &str| {
        let v = v.trim();
        let number = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
        let (n, unit) = (number.parse::<f64>().ok(), v.get(number.len()..).unwrap_or(""));
        let size = match (n, unit) {
            (Some(n), "%") => n * 0.01 * parent,
            (Some(n), "em") => n * parent,
            (Some(n), "" | "px") => n,
            (Some(_), _) => length_mm(v, px_mm)? / px_mm,
            (None, "inherit") => parent,
            // The named sizes, as CSS suggests them (CSS Fonts 3, 3.5).
            (None, _) => {
                DEFAULT_FONT_SIZE
                    * match v {
                        "xx-small" => 0.6,
                        "x-small" => 0.75,
                        "small" => 8.0 / 9.0,
                        "medium" => 1.0,
                        "large" => 1.2,
                        "x-large" => 1.5,
                        "xx-large" => 2.0,
                        _ => return None,
                    }
            }
        };
        (size.is_finite() && size >= 0.0).then_some(size)
    };
    let styled = attr(a, "style").and_then(|s| {
        let mut winner: Option<(bool, f64)> = None;
        for (_, v) in s.split(';').filter_map(|d| d.split_once(':')).filter(|(k, _)| k.trim().eq_ignore_ascii_case("font-size")) {
            let lower = v.trim().to_ascii_lowercase();
            let (value, important) = lower.strip_suffix("!important").map_or((lower.as_str(), false), |v| (v, true));
            if let Some(size) = read(value)
                && winner.is_none_or(|(held, _)| important || !held)
            {
                winner = Some((important, size));
            }
        }
        winner.map(|(_, size)| size)
    });
    styled.or_else(|| attr(a, "font-size").and_then(|v| read(&v.to_ascii_lowercase()))).unwrap_or(parent)
}

/// Whether an element's contents are only drawn through a reference (#11039): the contents of
/// `defs`, `clipPath`, `mask`, `symbol`, `marker` and `pattern` are not drawn where they stand.
fn defined_only(name: &str) -> bool {
    matches!(name, "defs" | "clipPath" | "mask" | "symbol" | "marker" | "pattern")
}

/// Whether an element and everything in it is left out of the drawing (#11039): the contents of
/// `defs`, `clipPath`, `mask`, `symbol`, `marker` and `pattern` are only drawn through a
/// reference, and `display: none` (as an attribute or in `style`) hides an element with its children.
/// A `symbol` or `svg` that a reference points at is drawn where the reference stands, not where
/// it is defined (#15538): it is the reference that draws it, so its own `display: none` does not
/// hide it. The reference that points at it, and the shapes it holds, keep their own.
fn not_drawn(name: &str, a: &[(String, String)], referenced: bool) -> bool {
    (defined_only(name) || hidden(a)) && !referenced
}

/// The radii of a `rect`'s corners (SVG 1.1, 9.2): `rx` along its width and `ry` along its
/// height, each standing in for the other where only one is given, and neither more than half the
/// side it runs along. Both zero where the corners are square. A radius is a length like the
/// rectangle's others ([`Lengths`]): it may carry a unit, and `rx` in percent is of the viewport's
/// width, `ry` of its height.
fn corner_radii(l: &Lengths, w: f64, h: f64) -> (f64, f64) {
    // A radius without a number, or a negative one (an error there), is read as not given.
    let given = |k: &str| attr(l.a, k).filter(|v| !numbers(v).is_empty()).map(|_| if k == "rx" { l.x(k) } else { l.y(k) }).filter(|r| *r >= 0.0);
    let (rx, ry) = match (given("rx"), given("ry")) {
        (Some(rx), Some(ry)) => (rx, ry),
        (Some(r), None) | (None, Some(r)) => (r, r),
        (None, None) => (0.0, 0.0),
    };
    let (rx, ry) = (rx.min(w / 2.0), ry.min(h / 2.0));
    if rx > 0.0 && ry > 0.0 { (rx, ry) } else { (0.0, 0.0) }
}

/// `a * b / c`, taken as `a` times the ratio first so that a `viewBox` of 1e308 does not overflow the
/// product, and the other way round where that ratio itself overflows.
fn scaled(a: f64, b: f64, c: f64) -> f64 {
    let r = a * (b / c);
    if r.is_finite() { r } else { a / c * b }
}

/// The root element's transformation (user units to millimetres, y flipped) and its sheet in
/// user units (`viewBox`, else `width` and `height` as a box at the origin), when it has one.
/// With both `width` and `height`, the `viewBox` is fitted to that box as the root's
/// `preserveAspectRatio` says ([`fit`]), as a nested `svg` is.
fn root_transform(a: &[(String, String)], px_mm: f64) -> (Tf, Option<[f64; 4]>) {
    let vb = attr(a, "viewBox").map(numbers).filter(|v| v.len() == 4);
    let (w, h) = (attr(a, "width").and_then(|v| length_mm(v, px_mm)), attr(a, "height").and_then(|v| length_mm(v, px_mm)));
    // With only one of the two given, the other follows from the shape of the `viewBox`, as an `auto`
    // size takes the intrinsic ratio: a root 100 mm wide with a 200 by 100 `viewBox` is 50 mm high.
    let missing = |k: &str| attr(a, k).is_none();
    let (w, h) = match (w, h, &vb) {
        (Some(w), None, Some(v)) if missing("height") && w > 0.0 && v[2] > 0.0 && v[3] > 0.0 => (Some(w), Some(scaled(w, v[3], v[2]))),
        (None, Some(h), Some(v)) if missing("width") && h > 0.0 && v[2] > 0.0 && v[3] > 0.0 => (Some(scaled(h, v[2], v[3])), Some(h)),
        _ => (w, h),
    };
    let ((sx, sy, tx, ty), ox, oy, sheet) = match (vb, w, h) {
        (Some(v), Some(w), Some(h)) if v[2] > 0.0 && v[3] > 0.0 => (fitted(a, w, h, v[2], v[3]), v[0], v[1], Some([v[0], v[1], v[2], v[3]])),
        (Some(v), _, _) => ((px_mm, px_mm, 0.0, 0.0), v[0], v[1], (v[2] > 0.0 && v[3] > 0.0).then_some([v[0], v[1], v[2], v[3]])),
        (None, Some(w), Some(h)) if w > 0.0 && h > 0.0 => ((px_mm, px_mm, 0.0, 0.0), 0.0, 0.0, Some([0.0, 0.0, w / px_mm, h / px_mm])),
        _ => ((px_mm, px_mm, 0.0, 0.0), 0.0, 0.0, None),
    };
    (Tf([sx, 0.0, 0.0, -sy, tx - ox * sx, oy * sy - ty]), sheet)
}

/// The length an element gives, in user units: an absolute length as that many pixels
/// ([`user_units`]), a percentage as that share of the viewport it stands in, and `None` where the
/// element gives none.
fn length_in(a: &[(String, String)], k: &str, px_mm: f64, viewport: Option<f64>) -> Option<f64> {
    let v = attr(a, k)?.trim();
    if let Some(percent) = v.strip_suffix('%') {
        let percent = numbers(percent).first().copied()?;
        return Some(percent / 100.0 * viewport?);
    }
    user_units(v, px_mm)
}

/// The viewport the root element establishes, in user units: its `viewBox` when it has one, else
/// its `width` and `height` as a box of pixels.
fn root_viewport(a: &[(String, String)], px_mm: f64) -> Viewport {
    if let Some(vb) = attr(a, "viewBox").map(numbers).filter(|v| v.len() == 4)
        && vb[2] > 0.0
        && vb[3] > 0.0
    {
        return Viewport { width: Some(vb[2]), height: Some(vb[3]) };
    }
    let px = |k: &str| attr(a, k).and_then(|v| length_mm(v, px_mm)).map(|mm| mm / px_mm);
    Viewport { width: px("width"), height: px("height") }
}

/// The box a referenced element is drawn in, in user units: the size the reference gives, else the
/// size the element declares, else the whole viewport the reference stands in (SVG 1.1 gives an
/// unsized instance 100% dimensions).
fn instance_box(a: &[(String, String)], px_mm: f64, r: Reference) -> Viewport {
    Viewport {
        width: r.size.width.or_else(|| length_in(a, "width", px_mm, r.containing.width)).or(r.containing.width),
        height: r.size.height.or_else(|| length_in(a, "height", px_mm, r.containing.height)).or(r.containing.height),
    }
}

/// What the reading does with the element a reference points at: draw it in this transformation,
/// what it holds standing in a viewport of this size, or draw nothing at all.
enum Ref {
    /// Draw it with this transformation. The viewport is the one its contents stand in, in the
    /// element's own user units: its `viewBox` when it has one, else the box it is drawn in.
    Draw(Tf, Viewport),
    /// Draw nothing: its box holds nothing.
    Nothing,
}

/// How an element's `viewBox` is fitted to its box (SVG 1.1, 7.8 `preserveAspectRatio`).
enum Fit {
    /// `none`: stretched to fill the box, x and y each by its own scale.
    Stretch,
    /// Scaled alike along x and y, to fit inside the box (`meet`) or to cover it (`slice`), and
    /// aligned in it along x and y: 0 at the start, 0.5 in the middle, 1 at the end.
    Keep { x: f64, y: f64, slice: bool },
}

/// The element's `preserveAspectRatio`. The default, `xMidYMid meet`, is also what a value that
/// does not follow the grammar gives.
fn fit(a: &[(String, String)]) -> Fit {
    let default = Fit::Keep { x: 0.5, y: 0.5, slice: false };
    let Some(value) = attr(a, "preserveAspectRatio") else { return default };
    let mut words = value.split_whitespace().peekable();
    // One `defer` may come first.
    words.next_if_eq(&"defer");
    let (align, slice) = match (words.next(), words.next(), words.next()) {
        (Some(align), None, None) => (align, false),
        (Some(align), Some("meet"), None) => (align, false),
        (Some(align), Some("slice"), None) => (align, true),
        _ => return default,
    };
    if align == "none" {
        return Fit::Stretch;
    }
    let along = |part: Option<&str>, axis: &str| match part?.strip_prefix(axis)? {
        "Min" => Some(0.0),
        "Mid" => Some(0.5),
        "Max" => Some(1.0),
        _ => None,
    };
    match (along(align.get(..4), "x"), along(align.get(4..), "Y")) {
        (Some(x), Some(y)) => Fit::Keep { x, y, slice },
        _ => default,
    }
}

/// The scales along x and y and the shift that fit a `viewBox` `vw` by `vh` to a box `w` by `h`,
/// as the element's `preserveAspectRatio` says ([`fit`]).
fn fitted(a: &[(String, String)], w: f64, h: f64, vw: f64, vh: f64) -> (f64, f64, f64, f64) {
    match fit(a) {
        Fit::Stretch => (w / vw, h / vh, 0.0, 0.0),
        // The drawing keeps its shape, scaled to fit the box or to cover it, and is aligned in it.
        Fit::Keep { x, y, slice } => {
            let k = if slice { (w / vw).max(h / vh) } else { (w / vw).min(h / vh) };
            (k, k, (w - vw * k) * x, (h - vh * k) * y)
        }
    }
}

/// The transformation that draws the element a reference points at: a `symbol` or `svg` is drawn
/// in the box the reference gives it, its `viewBox` fitted to the box as its `preserveAspectRatio`
/// says ([`fit`]). A box of no size, or a `viewBox` of no size, draws nothing.
fn reference_tf(a: &[(String, String)], px_mm: f64, r: Reference) -> Ref {
    let box_ = instance_box(a, px_mm, r);
    // A box of no size holds nothing: the shapes it would hold are left out.
    if box_.width.is_some_and(|w| w <= 0.0) || box_.height.is_some_and(|h| h <= 0.0) {
        return Ref::Nothing;
    }
    let Some(vb) = attr(a, "viewBox").map(numbers).filter(|v| v.len() == 4) else { return Ref::Draw(Tf::ID, box_) };
    // A `viewBox` of no size holds nothing either.
    if vb[2] <= 0.0 || vb[3] <= 0.0 {
        return Ref::Nothing;
    }
    let w = box_.width.unwrap_or(vb[2]);
    let h = box_.height.unwrap_or(vb[3]);
    let (sx, sy, tx, ty) = fitted(a, w, h, vb[2], vb[3]);
    // What the element holds is measured in the `viewBox`'s units, so a percentage in it is of
    // the `viewBox`, not of the box that is given in the units outside (SVG 1.1, 7.10).
    Ref::Draw(Tf::translate(tx - vb[0] * sx, ty - vb[1] * sy).mul(Tf::scale(sx, sy)), Viewport { width: Some(vb[2]), height: Some(vb[3]) })
}

/// The sheet of an SVG drawing in millimetres, in the coordinates its geometry comes out in: the
/// root's `viewBox` (else its `width` and `height`) through the same transformation. None when
/// the file gives no sheet.
pub fn svg_sheet(text: &str) -> Option<(Vec2, Vec2)> {
    svg_sheet_at(text, SVG_DEFAULT_DPI)
}

/// [`svg_sheet`] with the file's pixels read at `dpi` dots per inch ([`read_svg_drawing_at`]).
pub fn svg_sheet_at(text: &str, dpi: f64) -> Option<(Vec2, Vec2)> {
    let px_mm = px_mm_at(dpi);
    if text.len() > MAX_DRAWING_BYTES {
        return None;
    }
    let mut rd = Reader::from_reader(text.as_bytes());
    rd.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut elements = 0;
    while elements < MAX_ENTITIES {
        match rd.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                elements += 1;
                if e.local_name().as_ref() == b"svg" {
                    let (tf, sheet) = root_transform(&attrs(&e), px_mm);
                    let [x, y, w, h] = sheet?;
                    let (a, b) = (tf.apply(Vec2::new(x, y)), tf.apply(Vec2::new(x + w, y + h)));
                    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
                    return (lo.is_finite() && hi.is_finite() && hi.x > lo.x && hi.y > lo.y).then_some((lo, hi));
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
    None
}

/// The size of a viewport, in user units: `None` where it is not known.
#[derive(Clone, Copy, Default)]
struct Viewport {
    width: Option<f64>,
    height: Option<f64>,
}

/// What a reference (`use`) gives the element it points at (#15538): the size it states, and the
/// viewport it stands in, which a size in percent is read against.
#[derive(Clone, Copy, Default)]
struct Reference {
    /// The size the reference states, in user units.
    size: Viewport,
    /// The viewport the reference stands in, in user units.
    containing: Viewport,
    /// Whether the reference's own `visibility` is hidden: what it points at inherits that.
    hidden: bool,
    /// The reference's own font size, in user units: what it points at inherits that too.
    font_size: f64,
}

/// An open `switch`: how deep its children stand and what it has drawn.
struct Switch {
    depth: usize,
    /// A child whose conditions hold has been chosen.
    chosen: bool,
    /// For a `switch` none of whose children holds: how many elements were drawn before it. Its
    /// children are tried in turn until one has drawn something.
    fallback: Option<usize>,
}

/// The state of reading an SVG document: the file, the elements its references point at, and the
/// geometry read so far.
struct SvgReader<'a> {
    /// The file.
    text: &'a str,
    /// One pixel (a user unit, or a length without a unit) in millimetres.
    px_mm: f64,
    /// The elements the file names with `id`, and where each one is in it, so that a reference
    /// (`use`) to one of them can be read where the reference stands (#15538).
    ids: HashMap<String, Range<usize>>,
    /// Whether the elements named with `id` have been indexed yet: a file without a reference
    /// never pays for the index.
    indexed: bool,
    /// The `switch` elements none of whose children holds, each named by the byte its start tag
    /// ends at: found in one pass when the first `switch` is met.
    unheld: Option<HashSet<usize>>,
    /// The geometry read so far.
    out: Out,
    /// The references being read, so that a reference that leads back to itself is not read twice.
    chain: Vec<String>,
    /// Elements read while following references.
    work: usize,
    /// Bytes re-parsed while following `<use>` references.
    use_bytes: usize,
}

impl SvgReader<'_> {
    /// Read the elements of the file in the byte range `span`, drawn with `base` in place.
    /// `target` says the range holds the element a reference points at, with what the reference
    /// gives it.
    fn read_span(&mut self, span: Range<usize>, (base, base_paint): (Tf, Paint), depth: usize, target: Option<Reference>) -> Result<()> {
        let Some(part) = self.text.get(span.clone()) else { return Ok(()) };
        // Text is read untrimmed: a reference (`&amp;`) splits it, and the space beside one counts.
        let mut rd = Reader::from_reader(part.as_bytes());
        let mut buf = Vec::new();
        let mut stack: Vec<Tf> = Vec::new();
        // How each open element paints its shapes' insides, inherited by what it holds.
        let mut paints: Vec<Paint> = Vec::new();
        // The `visibility` in force inside each open element, in step with `stack`.
        let mut shown: Vec<bool> = Vec::new();
        // The font size of each open element, for what it holds.
        let mut sizes: Vec<f64> = Vec::new();
        let mut root: Option<Tf> = None;
        // The viewport the elements of this range stand in, in user units: the one the reference
        // that points at them stands in, else the one the root element establishes.
        let mut containing = target.map(|r| r.containing).unwrap_or_default();
        let mut pending_text: Option<(Tf, Vec2, f64, Option<String>)> = None;
        // The characters read so far for that `text` element, and how deep the element stands: it
        // has ended when the reading is back at that depth.
        let mut text_run = TextRun::default();
        let mut text_depth = 0;
        // While inside a `text` element whose text has ended before the element did: how deep the
        // element stands. Characters read there are counted once as an unread run.
        let mut after_text: Option<usize> = None;
        // The depth of the element whose contents are not drawn (#11039), while inside one.
        let mut skip_from: Option<usize> = None;
        // The nested `svg` elements that are open: how deep each stands, and the viewport to go
        // back to when it ends.
        let mut nested: Vec<(usize, Viewport)> = Vec::new();
        // Whether the element being read is the one a reference points at.
        let mut first = true;
        // The `switch` elements that are open. A `switch` draws the first child whose conditions
        // hold and no other; when none holds, the first child that draws something.
        let mut switches: Vec<Switch> = Vec::new();
        loop {
            let ev = rd.read_event_into(&mut buf).map_err(|e| IoError::Invalid(format!("SVG: {e}")))?;
            let (e, empty) = match &ev {
                Event::Start(e) => (Some(e.clone()), false),
                Event::Empty(e) => (Some(e.clone()), true),
                Event::End(_) => {
                    stack.pop();
                    shown.pop();
                    sizes.pop();
                    if after_text.is_some_and(|d| stack.len() <= d) {
                        after_text = None;
                    }
                    paints.pop();
                    if skip_from.is_some_and(|d| stack.len() <= d) {
                        skip_from = None;
                    }
                    // A nested `svg` that ends gives the viewport back to the one it stands in.
                    if nested.last().is_some_and(|(d, _)| stack.len() <= *d)
                        && let Some((_, outer)) = nested.pop()
                    {
                        containing = outer;
                    }
                    // The `text` element's own end ends its text, and so does the end of an
                    // element in it once there are characters.
                    if (stack.len() <= text_depth || text_run.has_text())
                        && let Some(place) = pending_text.take()
                    {
                        self.out.text(&text_run.characters, place)?;
                        text_run = TextRun::default();
                        if stack.len() > text_depth {
                            after_text = Some(text_depth);
                        }
                    }
                    while switches.last().is_some_and(|s| stack.len() < s.depth) {
                        if let Some(switch) = switches.pop() {
                            self.out.count_fallback(&switch);
                        }
                    }
                    buf.clear();
                    continue;
                }
                // A `text` element's characters: plain text, a CDATA section, and the references
                // between them, which the reader hands over one piece at a time. What an element
                // that is not drawn holds is no part of them.
                Event::Text(tx) => {
                    if pending_text.is_some() && skip_from.is_none() {
                        text_run.add(&String::from_utf8_lossy(tx.as_ref()));
                    } else if skip_from.is_none() {
                        self.out.unread(&mut after_text, &String::from_utf8_lossy(tx.as_ref()));
                    }
                    (None, false)
                }
                Event::CData(tx) => {
                    if pending_text.is_some() && skip_from.is_none() {
                        text_run.add(&String::from_utf8_lossy(tx.as_ref()));
                    } else if skip_from.is_none() {
                        self.out.unread(&mut after_text, &String::from_utf8_lossy(tx.as_ref()));
                    }
                    (None, false)
                }
                Event::GeneralRef(r) => {
                    if skip_from.is_none()
                        && let Some(ch) = reference_char(r)
                    {
                        let mut bytes = [0; 4];
                        let piece = ch.encode_utf8(&mut bytes);
                        if pending_text.is_some() { text_run.add(piece) } else { self.out.unread(&mut after_text, piece) }
                    }
                    (None, false)
                }
                Event::Eof => break,
                _ => (None, false),
            };
            let Some(e) = e else {
                buf.clear();
                continue;
            };
            // An element in a `text` ends its text once there are characters: what follows the
            // element is not read.
            if text_run.has_text()
                && let Some(place) = pending_text.take()
            {
                self.out.text(&text_run.characters, place)?;
                text_run = TextRun::default();
                after_text = Some(text_depth);
            }
            let a = attrs(&e);
            let parent = stack.last().copied().or(root).unwrap_or(base);
            let paint = Paint::of(&a, paints.last().copied().unwrap_or(base_paint));
            let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
            // A `symbol` or `svg` a reference points at is drawn in the box the reference gives it,
            // not where it is defined (#15538).
            let referenced = first && target.is_some() && matches!(name.as_str(), "symbol" | "svg");
            // `visibility` is inherited, and a descendant may show again what its parent hides
            // (SVG 1.1, 11.5): a hidden element draws nothing itself but its contents are read.
            let visible = own_visibility(&a).unwrap_or_else(|| shown.last().copied().unwrap_or(!target.is_some_and(|r| r.hidden)));
            let size = font_size(&a, self.px_mm, sizes.last().copied().unwrap_or(target.map_or(DEFAULT_FONT_SIZE, |r| r.font_size)));
            first = false;
            if depth > 0 {
                // A reference multiplies the work: the same element can be drawn many times over.
                self.work = self.work.saturating_add(1);
                if self.work > MAX_USE_WORK {
                    return Err(IoError::Invalid("the drawing is too complex".into()));
                }
            }
            // What is done with the element a reference points at: drawn in the box the reference
            // gives it, or not drawn at all when that box holds nothing.
            let mut pointed: Option<(Tf, Viewport)> = None;
            let mut nothing = false;
            let is_root = name == "svg" && depth == 0 && root.is_none();
            // A nested `svg` is drawn in the box its `x`, `y`, `width` and `height` give it, its
            // `viewBox` scaled to fit that box, as a reference draws the element it points at.
            let nested_svg = name == "svg" && !is_root && !referenced;
            if referenced {
                match reference_tf(&a, self.px_mm, target.unwrap_or_default()) {
                    Ref::Draw(t, inside) => pointed = Some((t, inside)),
                    Ref::Nothing => nothing = true,
                }
            } else if nested_svg {
                let at = Lengths { a: &a, px_mm: self.px_mm, viewport: containing };
                match reference_tf(&a, self.px_mm, Reference { size: Viewport::default(), containing, hidden: false, font_size: size }) {
                    Ref::Draw(t, inside) => pointed = Some((Tf::translate(at.x("x"), at.y("y")).mul(t), inside)),
                    Ref::Nothing => nothing = true,
                }
            }
            // A child of a `switch` is drawn only when no earlier child was and its conditions hold,
            // or, when no child's hold, while the earlier ones have drawn nothing.
            let unchosen = match switches.last_mut() {
                Some(s) if s.depth == stack.len() && skip_from.is_none() && switch_candidate(&name) => {
                    let draws = match s.fallback {
                        Some(before) => self.out.g.len() == before,
                        None => !s.chosen && conditions_hold(&name, &a),
                    };
                    s.chosen |= draws;
                    !draws
                }
                _ => false,
            };
            // A hidden `text` is left out with what it holds.
            if skip_from.is_some() || nothing || unchosen || not_drawn(&name, &a, referenced) || (name == "text" && !visible) {
                // Keep the stack in step with the end tags; draw nothing until this element closes.
                if !empty {
                    skip_from = skip_from.or(Some(stack.len()));
                    stack.push(parent);
                    paints.push(paint);
                    shown.push(visible);
                    sizes.push(size);
                    if stack.len() > MAX_DEPTH {
                        return Err(IoError::Invalid("SVG nested too deeply".into()));
                    }
                }
                buf.clear();
                continue;
            }
            let mut tf = match attr(&a, "transform") {
                Some(s) => parent.mul(parse_transform(s)),
                None => parent,
            };
            if is_root {
                let (r, _) = root_transform(&a, self.px_mm);
                root = Some(r);
                tf = r;
                // The root establishes the viewport its contents stand in.
                containing = root_viewport(&a, self.px_mm);
            }
            if let Some((t, inside)) = pointed {
                // The element a reference points at is drawn in the box the reference gives it,
                // and what it holds stands in that box, measured in the element's own units. A
                // nested `svg` gives its viewport back when it ends (below).
                tf = tf.mul(t);
                if !nested_svg {
                    containing = inside;
                }
            }
            if !tf.is_finite() {
                return Err(IoError::Invalid(OUT_OF_RANGE.into()));
            }
            // What the element gives as coordinates and lengths, in user units.
            let l = Lengths { a: &a, px_mm: self.px_mm, viewport: containing };
            match name.as_str() {
                _ if !visible && name != "use" => {}
                "path" => {
                    let mark = self.out.mark();
                    path(&mut self.out, tf, attr(&a, "d").unwrap_or(""))?;
                    self.out.fill(mark, paint)?;
                }
                "line" => self.out.line(tf, Vec2::new(l.x("x1"), l.y("y1")), Vec2::new(l.x("x2"), l.y("y2")))?,
                "rect" => {
                    let (x, y, w, h) = (l.x("x"), l.y("y"), l.x("width"), l.y("height"));
                    if w > 0.0 && h > 0.0 {
                        // The four sides in turn, each ending where its corner starts.
                        let (rx, ry) = corner_radii(&l, w, h);
                        let sides = [
                            (Vec2::new(x + rx, y), Vec2::new(x + w - rx, y)),
                            (Vec2::new(x + w, y + ry), Vec2::new(x + w, y + h - ry)),
                            (Vec2::new(x + w - rx, y + h), Vec2::new(x + rx, y + h)),
                            (Vec2::new(x, y + h - ry), Vec2::new(x, y + ry)),
                        ];
                        for (i, (from, to)) in sides.into_iter().enumerate() {
                            self.out.line(tf, from, to)?;
                            if rx > 0.0 {
                                // A rounded corner is a quarter of the ellipse whose centre is
                                // `rx` and `ry` in from the corner's two sides.
                                let centre = Vec2::new(if i < 2 { x + w - rx } else { x + rx }, if i == 1 || i == 2 { y + h - ry } else { y + ry });
                                let quarter = std::f64::consts::FRAC_PI_2;
                                self.out.elliptic(tf, centre, rx, ry, 0.0, (i as f64 - 1.0) * quarter, quarter)?;
                            }
                        }
                    }
                }
                "circle" => {
                    let r = l.r("r");
                    if r > 0.0 {
                        self.out.elliptic(tf, Vec2::new(l.x("cx"), l.y("cy")), r, r, 0.0, 0.0, std::f64::consts::TAU)?;
                    }
                }
                "ellipse" => {
                    let (rx, ry) = (l.x("rx"), l.y("ry"));
                    if rx > 0.0 && ry > 0.0 {
                        self.out.elliptic(tf, Vec2::new(l.x("cx"), l.y("cy")), rx, ry, 0.0, 0.0, std::f64::consts::TAU)?;
                    }
                }
                "polyline" | "polygon" => {
                    let mark = self.out.mark();
                    let pts = points_list(attr(&a, "points").unwrap_or(""));
                    for w in pts.windows(2) {
                        self.out.line(tf, w[0], w[1])?;
                    }
                    if name == "polygon"
                        && let (Some(f), Some(l)) = (pts.first(), pts.last())
                    {
                        self.out.line(tf, *l, *f)?;
                        self.out.fill(mark, paint)?;
                    }
                }
                "text" => {
                    // The first of these names that is not blank.
                    let field = ["data-field", "editable", "EditableText"]
                        .iter()
                        .filter_map(|key| attr(&a, key))
                        .map(|name| name.trim().chars().take(MAX_FIELD_CHARS).collect::<String>())
                        .find(|name| !name.is_empty());
                    pending_text = Some((tf, Vec2::new(l.x("x"), l.y("y")), size, field));
                }
                "use" => {
                    // A reference draws the element it points at, where the reference stands
                    // (#15538): that element and its contents are drawn as if they were here.
                    let href = attr(&a, "href").unwrap_or("").trim().to_string();
                    if let Some(id) = href.strip_prefix('#') {
                        // The elements the reference can point at are indexed once, when the
                        // first reference asks for them.
                        if !self.indexed {
                            self.ids = index_ids(self.text)?;
                            self.indexed = true;
                        }
                        // The size the reference gives the element it points at: an absolute size
                        // as it is, a percentage as that share of the viewport it stands in.
                        let stated = Viewport {
                            width: length_in(&a, "width", self.px_mm, containing.width),
                            height: length_in(&a, "height", self.px_mm, containing.height),
                        };
                        // The reference's own placement, appended to its transformation.
                        let at = tf.mul(Tf::translate(l.x("x"), l.y("y")));
                        if !self.ids.contains_key(id) {
                            self.out.left_out.missing_ids += 1;
                        }
                        self.read_reference(id, (at, paint), depth, Reference { size: stated, containing, hidden: !visible, font_size: size })?;
                    } else if !href.is_empty() {
                        self.out.left_out.other_files += 1;
                    }
                }
                "image" => self.out.left_out.pictures += 1,
                _ => {}
            }
            if name == "text" {
                // Its characters are what comes before it ends: an element with no contents has
                // none, and is not left waiting for the text of another element.
                text_run = TextRun::default();
                text_depth = stack.len();
                // An element with no contents has no characters: only a template's blank field
                // is kept from one.
                if empty && let Some(place) = pending_text.take() {
                    self.out.text("", place)?;
                }
            }
            if !empty {
                if nested_svg && let Some((_, inside)) = pointed {
                    // A nested `svg` is a viewport of its own for what it holds.
                    nested.push((stack.len(), containing));
                    containing = inside;
                }
                stack.push(tf);
                paints.push(paint);
                shown.push(visible);
                sizes.push(size);
                if stack.len() > MAX_DEPTH {
                    return Err(IoError::Invalid("SVG nested too deeply".into()));
                }
                if name == "switch" {
                    let at = span.start.saturating_add(rd.buffer_position() as usize);
                    let unheld = self.unheld.get_or_insert_with(|| unheld_switches(self.text));
                    let fallback = unheld.contains(&at).then_some(self.out.g.len());
                    switches.push(Switch { depth: stack.len(), chosen: false, fallback });
                }
            }
            buf.clear();
        }
        // A `text` element the file never closes still has the characters it was given.
        if let Some(place) = pending_text.take() {
            self.out.text(&text_run.characters, place)?;
        }
        for switch in &switches {
            self.out.count_fallback(switch);
        }
        Ok(())
    }

    /// Read the element a reference points at, drawn where the reference stands (#15538).
    fn read_reference(&mut self, id: &str, at: (Tf, Paint), depth: usize, reference: Reference) -> Result<()> {
        // A reference that leads back to itself is not read again.
        if self.chain.iter().any(|r| r == id) {
            return Ok(());
        }
        // A chain of references deeper than the reader follows is refused: the drawing would be
        // left incomplete, and a drawing that says so is better than one that does not.
        if depth >= MAX_USE_DEPTH {
            return Err(IoError::Invalid("the drawing is too complex".into()));
        }
        let Some(span) = self.ids.get(id).cloned() else { return Ok(()) };
        self.use_bytes = self.use_bytes.saturating_add(span.len());
        if self.use_bytes > MAX_USE_BYTES {
            return Err(IoError::Invalid("the drawing is too complex".into()));
        }
        self.chain.push(id.to_string());
        let read = self.read_span(span, at, depth + 1, Some(reference));
        self.chain.pop();
        read
    }
}

/// Read the geometry of an SVG document (millimetres, y up), without its warnings
/// ([`read_svg_drawing`]). A reference (a `use` element) is followed: the element it points at is
/// read where the reference stands (#15538).
pub fn read_svg(text: &str) -> Result<Vec<Geom2>> {
    read_svg_drawing(text).map(|d| d.geometry)
}

/// Read the geometry of an SVG document (millimetres, y up) and the warnings about curves kept as
/// drawn that the curve check refuses. A reference (a `use` element) is followed: the element it
/// points at is read where the reference stands (#15538).
pub fn read_svg_drawing(text: &str) -> Result<SvgDrawing> {
    read_svg_drawing_at(text, SVG_DEFAULT_DPI)
}

/// [`read_svg_drawing`] with the file's pixels (user units, and lengths without a unit) read at
/// `dpi` dots per inch instead of the 96 of CSS: a file drawn at 72 dpi then comes in at the size
/// it was drawn at (#20240). Lengths with their own unit (`mm`, `in`, `pt`…) keep it.
pub fn read_svg_drawing_at(text: &str, dpi: f64) -> Result<SvgDrawing> {
    let out = read_svg_out(text, dpi, false)?;
    Ok(SvgDrawing { geometry: out.g, warnings: out.warnings, fill_warnings: out.fill_warnings, left_out: out.left_out })
}

/// [`read_svg`], with the texts a template marks as fields that fill in: each one's place in the
/// geometry and its field's name, from a `data-field` attribute or FreeCAD's documented
/// `freecad:editable` (`freecad:EditableText` in older files) on the `text` element.
/// A field with no characters is kept, as a text with none, so that it can be filled in. Also
/// answers how many texts had characters after their first run, which are not read.
pub fn read_svg_with_fields(text: &str) -> Result<(Vec<Geom2>, Vec<(usize, String)>, usize)> {
    let out = read_svg_out(text, SVG_DEFAULT_DPI, true)?;
    Ok((out.g, out.fields, out.unread_runs))
}

/// The most characters of a field's name a template's text keeps.
const MAX_FIELD_CHARS: usize = 64;

/// Read an SVG document at `dpi`: its geometry, the warnings about its curves and the texts marked as fields.
fn read_svg_out(text: &str, dpi: f64, keep_empty_fields: bool) -> Result<Out> {
    if text.len() > MAX_DRAWING_BYTES {
        return Err(IoError::Invalid("the SVG file is too large".into()));
    }
    let mut reader = SvgReader {
        text,
        px_mm: px_mm_at(dpi),
        ids: HashMap::new(),
        indexed: false,
        unheld: None,
        out: Out {
            g: Vec::new(),
            warnings: Vec::new(),
            fill_warnings: Vec::new(),
            fields: Vec::new(),
            clockwise: Vec::new(),
            keep_empty_fields,
            unread_runs: 0,
            left_out: SvgLeftOut::default(),
        },
        chain: Vec::new(),
        work: 0,
        use_bytes: 0,
    };
    reader.read_span(0..text.len(), (Tf::ID, Paint::default()), 0, None)?;
    Ok(reader.out)
}

/// The elements a file names with `id`, and where each one is in the file, so that a reference
/// (`use`) to one of them can be read where the reference stands (#15538). The scan is bounded: a
/// file that nests deeper than the reader reads, or names more elements than a drawing can hold,
/// is refused rather than indexed without end.
fn index_ids(text: &str) -> Result<HashMap<String, Range<usize>>> {
    let mut ids: HashMap<String, Range<usize>> = HashMap::new();
    let mut rd = Reader::from_reader(text.as_bytes());
    rd.config_mut().trim_text(true);
    let mut buf = Vec::new();
    // The elements that are open, and the byte each one starts at.
    let mut open: Vec<(Option<String>, usize)> = Vec::new();
    loop {
        let start = rd.buffer_position() as usize;
        let ev = rd.read_event_into(&mut buf);
        let end = rd.buffer_position() as usize;
        match &ev {
            Ok(Event::Start(e)) => {
                // The open elements are a stack: a file that nests deeper than the reader reads
                // is refused, so that the stack cannot grow without end.
                if open.len() >= MAX_DEPTH {
                    return Err(IoError::Invalid("the SVG file nests too deeply to index its references".into()));
                }
                open.push((id_of(e), start));
            }
            Ok(Event::Empty(e)) => {
                if let Some(id) = id_of(e) {
                    ids.entry(id).or_insert(start..end);
                }
            }
            Ok(Event::End(_)) => {
                if let Some((id, from)) = open.pop()
                    && let Some(id) = id
                {
                    ids.entry(id).or_insert(from..end);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
        if ids.len() >= MAX_ENTITIES {
            return Err(IoError::Invalid("the SVG file names too many elements to index its references".into()));
        }
    }
    Ok(ids)
}

/// The `id` an element is named by, when it has one.
fn id_of(e: &BytesStart) -> Option<String> {
    let a = attrs(e);
    attr(&a, "id").map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The text of an SVG file's bytes: a UTF-8 byte-order mark is dropped and UTF-16 files (with
/// their mark, as some Windows tools write them) are decoded. A gzip-compressed file (`.svgz`
/// under any name) is refused with a clear error instead of being read as text (#9641).
pub fn decode_svg(bytes: &[u8]) -> Result<String> {
    if bytes.len() > MAX_DRAWING_BYTES {
        return Err(IoError::Invalid("the SVG file is too large".into()));
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(IoError::Invalid(
            "this SVG is gzip-compressed (an .svgz file); SolidCraft reads plain SVG only: save it as plain (uncompressed) SVG in a vector editor first"
                .into(),
        ));
    }
    let utf16 = |rest: &[u8], le: bool| -> String {
        let units = rest.as_chunks::<2>().0.iter().map(|&pair| if le { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) });
        char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    };
    Ok(match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    })
}

/// Why [`read_svg`] found nothing to import in `text`, in words for the person inserting it
/// (#9641): a picture embedded in an SVG, shapes drawn only from another file, or a file that is
/// not an SVG drawing at all, rather than a bare "no geometry".
pub fn svg_nothing_to_import(text: &str) -> String {
    let mut rd = Reader::from_reader(text.as_bytes());
    rd.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let (mut svg, mut images, mut external_uses, mut elements) = (false, 0usize, 0usize, 0usize);
    let mut broken = None;
    while elements < MAX_ENTITIES {
        match rd.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                elements += 1;
                match e.local_name().as_ref() {
                    b"svg" => svg = true,
                    b"image" => images += 1,
                    b"use" => {
                        let a = attrs(&e);
                        if attr(&a, "href").is_some_and(|h| !h.trim_start().starts_with('#')) {
                            external_uses += 1;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                broken = Some(e.to_string());
                break;
            }
        }
        buf.clear();
    }
    if !svg {
        return match broken {
            Some(e) => format!("the file is not a readable SVG drawing ({e})"),
            None => "the file is not an SVG drawing: it has no <svg> element (it may be a picture or a web page saved with an .svg name)".into(),
        };
    }
    if images > 0 {
        return format!(
            "the SVG holds only {} embedded picture{} (<image>), not outlines, so there is nothing to draw in the sketch; trace the picture into paths in a vector editor, or save it as PNG/JPEG and use Insert > Canvas, then Canvas to Sketch",
            if images == 1 { "an" } else { "several" },
            if images == 1 { "" } else { "s" }
        );
    }
    if external_uses > 0 {
        return "the SVG's shapes are drawn with <use> from another file, which SolidCraft does not follow; save the drawing as a single self-contained SVG first".into();
    }
    "the SVG has no shapes SolidCraft reads (path, line, rect, circle, ellipse, polyline, polygon or text)".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet: the viewBox in the millimetres `width` and `height` give, else in pixels; only
    /// `width` and `height` make a sheet at the origin; without either there is none.
    #[test]
    fn the_sheet_follows_the_root_like_the_geometry() {
        let close = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
        let both = svg_sheet(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 200 100"/>"#).unwrap();
        assert!(close(both.0, Vec2::new(0.0, -50.0)) && close(both.1, Vec2::new(100.0, 0.0)), "{both:?}");
        let vb = svg_sheet(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 20 200 100"/>"#).unwrap();
        assert!(close(vb.0, Vec2::new(0.0, -100.0 * PX_MM)) && close(vb.1, Vec2::new(200.0 * PX_MM, 0.0)), "{vb:?}");
        let wh = svg_sheet(r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="20mm"/>"#).unwrap();
        assert!(close(wh.0, Vec2::new(0.0, -20.0)) && close(wh.1, Vec2::new(30.0, 0.0)), "{wh:?}");
        assert!(svg_sheet(r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="3" height="4"/></svg>"#).is_none());
        assert!(svg_sheet(r#"<svg viewBox="0 0 0 10"/>"#).is_none(), "a sheet without area is none");
    }

    /// SVG 1.1, 7.8: the root fits its `viewBox` to its `width` and `height` as its
    /// `preserveAspectRatio` says, like a nested `svg`. The default, `xMidYMid meet`, keeps the
    /// shape; only `none` stretches it.
    #[test]
    fn the_root_fits_its_viewbox_as_preserve_aspect_ratio_says() {
        let near = |a: Vec2, x: f64, y: f64| a.dist(Vec2::new(x, y)) < 1e-9;
        // A 10 by 10 `viewBox` on a root 20 mm wide and 10 mm high; the line runs from (0, 0) to (10, 10).
        let line = |ratio: &str| {
            let g = read_svg(&format!(r#"<svg width="20mm" height="10mm" viewBox="0 0 10 10"{ratio}><line x1="0" y1="0" x2="10" y2="10"/></svg>"#))
                .unwrap();
            match g.as_slice() {
                [Geom2::Line(a, b)] => (*a, *b),
                other => panic!("{ratio}: expected one line, got {other:?}"),
            }
        };
        // The default: one millimetre to the unit, centred along x.
        let (a, b) = line("");
        assert!(near(a, 5.0, 0.0) && near(b, 15.0, -10.0), "default: {a:?} {b:?}");
        let (a, b) = line(r#" preserveAspectRatio="xMinYMin""#);
        assert!(near(a, 0.0, 0.0) && near(b, 10.0, -10.0), "xMinYMin: {a:?} {b:?}");
        // `slice`: two to the unit, the 20 high drawing cut to the box in the middle.
        let (a, b) = line(r#" preserveAspectRatio="xMidYMid slice""#);
        assert!(near(a, 0.0, 5.0) && near(b, 20.0, -15.0), "slice: {a:?} {b:?}");
        // `none`: two to the unit along x, one along y.
        let (a, b) = line(r#" preserveAspectRatio="none""#);
        assert!(near(a, 0.0, 0.0) && near(b, 20.0, -10.0), "none: {a:?} {b:?}");
        // The sheet is the `viewBox` where the drawing puts it.
        let sheet = svg_sheet(r#"<svg width="20mm" height="10mm" viewBox="0 0 10 10"/>"#).unwrap();
        assert!(near(sheet.0, 5.0, -10.0) && near(sheet.1, 15.0, 0.0), "{sheet:?}");
    }

    /// A `switch` draws the first child whose conditions hold and none of the others (SVG 1.1,
    /// 5.8). Every child was drawn, so a file with a fallback (the way Illustrator and Inkscape write
    /// one) came in twice.
    #[test]
    fn a_switch_draws_its_first_child_whose_conditions_hold() {
        let ends = |body: &str| -> Vec<f64> {
            let g = read_svg(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 96 96">{body}</svg>"#)).unwrap();
            g.iter()
                .map(|g| match g {
                    Geom2::Line(_, b) => (b.x / PX_MM).round(),
                    other => panic!("not a line: {other:?}"),
                })
                .collect()
        };
        let line = |x: u32, extra: &str| format!(r#"<line x2="{x}" {extra}/>"#);
        // No conditions: the first child, and only it.
        assert_eq!(ends(&format!("<switch>{}{}</switch>", line(10, ""), line(20, ""))), [10.0]);
        // A `title` is no choice; a child that states an extension nobody supports (even empty) is passed over.
        assert_eq!(
            ends(&format!("<switch><title>t</title>{}{}</switch>", line(10, r#"requiredExtensions="http://ns.example/x""#), line(20, ""))),
            [20.0]
        );
        assert_eq!(ends(&format!("<switch>{}{}</switch>", line(10, r#"requiredExtensions="""#), line(20, ""))), [20.0]);
        // Languages: English (with or without a region) holds, another does not, an empty list does not.
        let langs = format!(
            "<switch>{}{}{}{}</switch>",
            line(10, r#"systemLanguage="de, fr""#),
            line(20, r#"systemLanguage="""#),
            line(30, r#"systemLanguage="de,EN-us""#),
            line(40, "")
        );
        assert_eq!(ends(&langs), [30.0]);
        // The first child that holds, whatever it holds; a `requiredFeatures` always holds.
        assert_eq!(
            ends(&format!("<switch>{}{}</switch>", line(10, r#"requiredFeatures="http://www.w3.org/TR/SVG11/feature#Shape""#), line(20, ""))),
            [10.0]
        );
        // A chosen group draws everything in it; a switch inside a group chooses for itself, and a self-closing one chooses nothing.
        let nested = format!(
            "<switch><g>{}{}</g>{}</switch><g><switch>{}{}</switch>{}</g><switch/>",
            line(1, ""),
            line(2, ""),
            line(3, ""),
            line(4, ""),
            line(5, ""),
            line(6, "")
        );
        assert_eq!(ends(&nested), [1.0, 2.0, 4.0, 6.0]);
        // A hidden child that holds is still the choice: the others stay out.
        assert_eq!(ends(&format!("<switch>{}{}</switch>", line(10, r#"display="none""#), line(20, ""))), Vec::<f64>::new());
        // No child in English and none without a condition: the first child that draws something,
        // with a warning (an empty group and a hidden shape draw nothing).
        let (de, fr) = (r#"systemLanguage="de""#, r#"systemLanguage="fr""#);
        let drawing = |body: &str| {
            let d = read_svg_drawing(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 96 96">{body}</svg>"#))
                .unwrap();
            (d.geometry.len(), d.left_out.warnings())
        };
        let warning = "1 <switch> element(s) have no version in English, so the first one in each was used";
        assert_eq!(ends(&format!("<switch>{}{}</switch>", line(10, de), line(20, fr))), [10.0]);
        assert_eq!(
            ends(&format!(
                r#"<switch><g {de}/>{}<g {fr}>{}{}</g>{}</switch>"#,
                line(10, r#"systemLanguage="de" display="none""#),
                line(20, ""),
                line(30, ""),
                line(40, fr)
            )),
            [20.0, 30.0]
        );
        assert_eq!(drawing(&format!("<switch>{}{}</switch>", line(10, de), line(20, fr))), (1, vec![warning.to_string()]));
        // Text children are tried the same way.
        let texts = format!("<switch><text {de}>Hallo</text><text {fr}><tspan>Salut</tspan></text></switch>");
        assert_eq!(drawing(&texts), (1, vec![warning.to_string()]));
        // A switch reached by a reference falls back too.
        let referred = format!(r##"<defs><switch id="s">{}{}</switch></defs><use href="#s"/>"##, line(10, de), line(20, fr));
        assert_eq!(drawing(&referred), (1, vec![warning.to_string()]));
        // A child that holds is drawn alone, without a warning; so is a switch that draws nothing.
        assert_eq!(drawing(&format!("<switch>{}{}</switch>", line(10, de), line(20, ""))), (1, Vec::new()));
        assert_eq!(drawing(&format!("<switch><g {de}/></switch>{}", line(10, ""))), (1, Vec::new()));
        // A draw.io label is a `switch` of a `foreignObject`, which is not drawn, and the `text` that says the same.
        let feature = "http://www.w3.org/TR/SVG11/feature#Extensibility";
        let label = |conditions: &str| {
            format!(
                r#"<rect x="0" y="0" width="80" height="60"/><g><switch><foreignObject width="100%" height="100%" {conditions}><div xmlns="http://www.w3.org/1999/xhtml">Pump</div></foreignObject><text x="40" y="34" font-size="12px" text-anchor="middle">Pump</text></switch></g>"#
            )
        };
        for conditions in [format!(r#"requiredFeatures="{feature}""#), String::new()] {
            let d =
                read_svg_drawing(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96">{}</svg>"#, label(&conditions))).unwrap();
            let texts = d.geometry.iter().filter(|g| matches!(g, Geom2::Text { .. })).count();
            assert_eq!((d.geometry.len(), texts, d.left_out.warnings()), (5, 1, Vec::new()), "{conditions}");
        }
        // draw.io ends a file with a `switch` of an empty group, which keeps the note after it out.
        let closing = format!(
            r#"<switch><g requiredFeatures="{feature}"/><a transform="translate(0,-5)" xlink:href="https://www.drawio.com/doc"><text x="50%" y="100%">Text is not SVG - cannot display</text></a></switch>"#
        );
        assert_eq!(drawing(&format!("{}{closing}", line(10, ""))), (1, Vec::new()));
        // Outside a switch every child is drawn.
        assert_eq!(ends(&format!("{}{}", line(10, ""), line(20, ""))), [10.0, 20.0]);
    }

    /// A root with a `width` but no `height` (or the reverse) takes the other from the shape of its
    /// `viewBox`, as an `auto` size does: 100 mm wide over a 200 by 100 `viewBox` is 50 mm high, half a
    /// millimetre to the unit. It was read at a pixel to the unit, 52.9 mm wide.
    #[test]
    fn a_root_with_a_width_or_a_height_alone_takes_the_other_from_its_viewbox() {
        let near = |a: Vec2, x: f64, y: f64| a.dist(Vec2::new(x, y)) < 1e-9;
        let line = r#"<line x1="0" y1="0" x2="200" y2="100"/>"#;
        for size in [r#"width="100mm""#, r#"height="50mm""#, r#"width="3.937007874015748in""#, r#"width="377.9527559055118""#] {
            let svg = format!(r#"<svg {size} viewBox="0 0 200 100">{line}</svg>"#);
            let g = read_svg(&svg).unwrap();
            assert!(matches!(g.as_slice(), [Geom2::Line(a, b)] if near(*a, 0.0, 0.0) && near(*b, 100.0, -50.0)), "{size}: {g:?}");
            let sheet = svg_sheet(&svg).unwrap();
            assert!(near(sheet.0, 0.0, -50.0) && near(sheet.1, 100.0, 0.0), "{size}: {sheet:?}");
        }
        // With a size in percent, or none, there is no length to follow: a pixel to the unit, as before.
        for size in [r#"width="100%""#, ""] {
            let g = read_svg(&format!(r#"<svg {size} viewBox="0 0 200 100">{line}</svg>"#)).unwrap();
            assert!(matches!(g.as_slice(), [Geom2::Line(_, b)] if near(*b, 200.0 * PX_MM, -100.0 * PX_MM)), "{size}: {g:?}");
        }
        // A size so large that the product of length and side overflows before the division: the ratio is 1.
        for size in [r#"width="100mm""#, r#"height="100mm""#] {
            let g = read_svg(&format!(r#"<svg {size} viewBox="0 0 1e308 1e308"><line x1="0" y1="0" x2="1e308" y2="1e308"/></svg>"#)).unwrap();
            assert!(matches!(g.as_slice(), [Geom2::Line(a, b)] if near(*a, 0.0, 0.0) && near(*b, 100.0, -100.0)), "{size}: {g:?}");
        }
        // Both given: the box they make, as before.
        let g = read_svg(&format!(r#"<svg width="100mm" height="100mm" viewBox="0 0 200 100">{line}</svg>"#)).unwrap();
        assert!(matches!(g.as_slice(), [Geom2::Line(a, b)] if near(*a, 0.0, -25.0) && near(*b, 100.0, -75.0)), "{g:?}");
    }

    /// The parser recurses over groups and reads numbers out of a document the user did not write,
    /// so none of these may panic: `catch_unwind` turns one into a failed test, the way
    /// `hostile_files_never_panic` does for STEP (solidcraft#469).
    #[test]
    fn hostile_svg_never_panics() {
        let good = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
            <g transform="translate(10 5)"><rect x="1" y="2" width="3" height="4"/><path d="M0 0 L5 5 Z"/></g>
        </svg>"#;
        let mut cases: Vec<String> = vec![
            String::new(),
            "<svg".into(),
            "<svg><".into(),
            "<svg><path d=".into(),
            "<svg><path d='M 1 1 L'/></svg>".into(),
            "<svg><path d='M nan nan L inf inf'/></svg>".into(),
            "<svg><path d='M 1e400 1e400 L 1 1'/></svg>".into(),
            "<svg><rect width='-1' height='-1'/></svg>".into(),
            "<svg><use href='#a'/><g id='a'><use href='#a'/></g></svg>".into(),
            format!("<svg>{}{}</svg>", "<g>".repeat(300), "</g>".repeat(300)),
            format!("<svg>{}</svg>", "<g>".repeat(300)),
            "<svg><![CDATA[<g>]]></svg>".into(),
            "<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><svg>&x;</svg>".into(),
            format!("<svg><path d='{}'/></svg>", "L 1 1 ".repeat(20_000)),
        ];
        for cut in (0..good.len()).step_by(13) {
            cases.push(good.get(..cut).unwrap_or("").to_string());
        }
        for (from, to) in [("10mm", "-10mm"), ("0 0 100 50", "0 0 0 0"), ("<g ", "<x "), ("rect", "rectx")] {
            cases.push(good.replacen(from, to, 3));
        }
        for c in &cases {
            let r = std::panic::catch_unwind(|| read_svg(c));
            assert!(r.is_ok(), "panicked on {:?}", c.get(..c.len().min(200)));
        }
    }

    #[test]
    fn shapes_paths_and_units() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
            <rect x="10" y="10" width="20" height="10"/>
            <circle cx="50" cy="25" r="5"/>
            <g transform="translate(70 0)"><path d="M0 0 C 10 0 10 10 20 10 Q 25 20 30 10 A 5 5 0 0 1 40 10 Z"/></g>
            <ellipse cx="80" cy="40" rx="6" ry="3"/>
        </svg>"#;
        let g = read_svg(svg).unwrap();
        // rect 4 lines, circle, the path, ellipse. The path's closing line crosses its cubic and
        // its arc, so it comes in as the three loops it fills (decision 62): the cubic's start
        // and the line, the cubic's rest, the quad, the arc's start and the line, and the arc's
        // end and the line.
        assert_eq!(g.len(), 4 + 1 + 8 + 1, "{g:?}");
        // y flipped: the circle centre is at (50, -25) in mm.
        assert!(g.iter().any(|x| matches!(x, Geom2::Circle(c, r) if c.dist(Vec2::new(50.0, -25.0)) < 1e-9 && (r - 5.0).abs() < 1e-9)));
        assert!(g.iter().any(|x| matches!(x, Geom2::Spline { control: true, .. })));
        assert!(g.iter().any(|x| matches!(x, Geom2::Conic { .. })));
        assert!(g.iter().any(|x| matches!(x, Geom2::Arc { .. })));
        assert!(g.iter().any(|x| matches!(x, Geom2::Ellipse { minor, .. } if (minor - 3.0).abs() < 1e-3)));
        assert!(read_svg("<svg><path d='M 1e400 0 L nan 3'/></svg>").is_ok());
        assert!(read_svg("<svg").is_err() || read_svg("<svg").is_ok());
        // Plain pixels.
        let g = read_svg(r#"<svg><line x1="0" y1="0" x2="96" y2="0"/></svg>"#).unwrap();
        assert!(matches!(g[0], Geom2::Line(a, b) if (a.dist(b) - 25.4).abs() < 1e-9));
    }

    /// An arc flag is one character, `0` or `1` (the SVG path grammar), so a writer may leave out
    /// the separators around it. Each compact path here must read as its spaced form does.
    #[test]
    fn arc_flags_without_separators_read_as_flags() {
        let read = |d: &str| read_svg(&format!(r#"<svg width="24mm" height="24mm" viewBox="0 0 24 24"><path d="{d}"/></svg>"#)).unwrap();
        // Half a circle of radius 5 from (0, 0) to (10, 0): `0110` is the flags 0 and 1, then 10.
        let half = read("M0 0 a5 5 0 0 1 10 0");
        assert!(matches!(half.as_slice(), [Geom2::Arc { c, .. }] if c.dist(Vec2::new(5.0, 0.0)) < 1e-9), "{half:?}");
        for compact in ["M0 0a5 5 0 0110 0", "M0 0a5 5 0 01 10 0", "M0 0a5 5 0 0 110 0", "M0 0a5,5,0,0,1,10,0"] {
            assert_eq!(read(compact), half, "{compact}");
        }
        // `01.5` is the flags 0 and 1, then .5.
        assert_eq!(read("M0 0a5 5 0 01.5 9"), read("M0 0 a5 5 0 0 1 0.5 9"));
        // A circle as two half arcs, the way minified icons write it: `11-18` is the flags 1 and
        // 1, then -18, and the second arc has no command letter of its own.
        let circle = read("M21 12a9 9 0 11-18 0 9 9 0 0118 0z");
        assert_eq!(circle, read("M21 12 a9 9 0 1 1 -18 0 a9 9 0 0 1 18 0 z"));
        let centres: Vec<Vec2> = circle.iter().filter_map(|g| if let Geom2::Arc { c, .. } = g { Some(*c) } else { None }).collect();
        assert!(matches!(centres.as_slice(), [a, b] if a.dist(Vec2::new(12.0, -12.0)) < 1e-9 && b.dist(Vec2::new(12.0, -12.0)) < 1e-9), "{circle:?}");
    }

    #[test]
    fn a_cubic_within_the_zone_tolerance_of_its_chord_is_a_line() {
        let read = |path, transform| {
            read_svg(&format!(r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><path transform="{transform}" d="{path}"/></svg>"#))
        };
        let spline = |g: &[Geom2]| matches!(g, [Geom2::Spline { pts, control: true, degree: 3 }] if pts.len() == 4);
        assert!(read("M1 1 C1 1 1 1 1 1", "").unwrap().is_empty());
        // 0.000005 mm off its chord, within the zone tolerance (0.00001 mm): a line. Measured
        // after the transform, ten times that is a curve.
        let path = "M0 0 C1 0.000005 2 0.000005 3 0";
        assert!(matches!(read(path, "").unwrap().as_slice(), [Geom2::Line(_, _)]));
        assert!(spline(&read(path, "scale(10)").unwrap()));
        assert!(spline(&read("M0 0 C1 0.0005 2 0.0005 3 0", "").unwrap()));
        // Equal endpoints do not make a curve degenerate.
        assert!(spline(&read("M0 0 C10 10 -10 10 0 0", "").unwrap()));
        // Collinear and overshooting its ends, each of these cubics stops and turns back, which
        // the curve check refuses: both are imported as drawn, each with a warning naming it.
        let d = read_svg_drawing(
            r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0 L0 5 M0 0 C-10 0 20 0 1 0 M0 3 C-10 3 20 3 1 3"/></svg>"#,
        )
        .unwrap();
        assert!(matches!(d.geometry.as_slice(), [Geom2::Line(..), Geom2::Spline { .. }, Geom2::Spline { .. }]), "{:?}", d.geometry);
        assert_eq!(d.warnings.iter().map(|w| (w.number, w.unchecked.is_none())).collect::<Vec<_>>(), [(2, true), (3, true)]);
        assert!(
            d.warnings[1].to_string().starts_with("curve 3 of the drawing, from (0.0000, -3.0000) to (1.0000, -3.0000) mm, bends"),
            "{}",
            d.warnings[1]
        );
        // Collinear, stopping at its middle and turning back (x reaches 2, ends at 1): split
        // there, each half would be within the zone tolerance of its chord, and the lines 0 to 2
        // and 2 to 1 would fold over each other. It is kept as drawn, with a warning.
        let d = read_svg_drawing(r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0 C3 0 2 0 1 0"/></svg>"#).unwrap();
        assert!(matches!(d.geometry.as_slice(), [Geom2::Spline { .. }]), "{:?}", d.geometry);
        assert_eq!(d.warnings.iter().map(|w| (w.number, w.unchecked.is_none())).collect::<Vec<_>>(), [(1, true)]);
    }

    /// The geometry read from a drawing as its loops (pieces end to end, in the order read), each
    /// turned into profile segments.
    fn loops_of(name: &str, geometry: &[Geom2]) -> Vec<solidcraft_values::Loop2> {
        use solidcraft_values::{Loop2, Seg2};
        let mut loops: Vec<Loop2> = Vec::new();
        let mut segs: Vec<Seg2> = Vec::new();
        for g in geometry {
            let seg = match g {
                Geom2::Line(a, b) => Seg2::Line { a: *a, b: *b },
                Geom2::Spline { pts, control: true, degree: 3 } => {
                    let [p0, p1, p2, p3] = pts.as_slice() else { panic!("four cubic controls") };
                    Seg2::Cubic { p0: *p0, p1: *p1, p2: *p2, p3: *p3 }
                }
                Geom2::Arc { c, a, b } => {
                    let start = (*a - *c).angle();
                    Seg2::Arc { center: *c, radius: a.dist(*c), start, sweep: ((*b - *c).angle() - start).rem_euclid(std::f64::consts::TAU) }
                }
                other => panic!("{name}: unexpected imported geometry: {other:?}"),
            };
            // An arc is read counter-clockwise: it runs the loop's way from the end it meets.
            let seg = match segs.last() {
                Some(last) if last.end().dist(seg.start()) > 1e-6 && last.end().dist(seg.end()) <= 1e-6 => seg.reversed(),
                _ => seg,
            };
            segs.push(seg);
            if segs.first().is_some_and(|f| f.start().dist(seg.end()) <= 1e-6) && (segs.len() > 1 || matches!(seg, Seg2::Arc { .. })) {
                loops.push(Loop2 { segs: std::mem::take(&mut segs) });
            }
        }
        assert!(segs.is_empty(), "{name}: an open loop is left: {segs:?}");
        loops
    }

    /// The drawing's loops made into regions (a loop running counter-clockwise an outline, one
    /// running clockwise a hole of the least outline round it), each extruded 2 mm on its own to
    /// a valid solid: the regions' count and their total volume.
    fn extruded(name: &str, geometry: &[Geom2]) -> (usize, f64) {
        use solidcraft_values::{Plane, Region2};
        let loops = loops_of(name, geometry);
        let area = |l: &solidcraft_values::Loop2| l.segs.iter().map(|s| s.area_term()).sum::<f64>();
        let inside = |p: Vec2, l: &solidcraft_values::Loop2| {
            // Winding by the loop's chords, fine enough for these test outlines.
            let pts: Vec<Vec2> = l.segs.iter().flat_map(|s| (0..64).map(move |i| s.point_at(f64::from(i) / 64.0))).collect();
            let turn: f64 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| (*a - p).cross(*b - p).det_atan2((*a - p).dot(*b - p))).sum();
            turn.abs() > 1.0
        };
        // A loop inside an even number of others is an outline; one inside an odd number a hole
        // of the least loop round it (each loop's middle point tested).
        let within = |i: usize| -> Vec<usize> {
            let at = loops[i].segs[0].point_at(0.5);
            (0..loops.len()).filter(|&j| j != i && area(&loops[j]).abs() > area(&loops[i]).abs() && inside(at, &loops[j])).collect()
        };
        let mut regions: Vec<(usize, Region2)> = Vec::new();
        for i in (0..loops.len()).filter(|&i| within(i).len() % 2 == 0) {
            regions.push((i, Region2 { outer: loops[i].clone(), holes: Vec::new() }));
        }
        for i in (0..loops.len()).filter(|&i| within(i).len() % 2 == 1) {
            let owner = within(i).into_iter().min_by(|&a, &b| area(&loops[a]).abs().total_cmp(&area(&loops[b]).abs())).unwrap();
            let r = regions.iter_mut().find(|(o, _)| *o == owner).unwrap_or_else(|| panic!("{name}: a hole in no outline"));
            r.1.holes.push(loops[i].clone());
        }
        let regions: Vec<Region2> = regions.into_iter().map(|(_, r)| r).collect();
        let mut volume = 0.0;
        for region in &regions {
            let bodies = solidcraft_kernel::extrude(&Plane::XY, std::slice::from_ref(region), 0.0, 2.0)
                .unwrap_or_else(|e| panic!("{name}: {e:?}: {region:?} of {geometry:?}"));
            assert_eq!(bodies.len(), 1, "{name}");
            volume += solidcraft_kernel::measure_mass(&bodies[0]).unwrap().volume;
            let check = solidcraft_kernel::validity(&bodies[0]);
            assert!(check.ok(), "{name}: {check:?}");
        }
        (regions.len(), volume)
    }

    /// Synthetic outlines (#16190). e and f each have a cubic whose inner control points almost
    /// meet its start: about 0.00053 mm off its chord, above the zone tolerance, so it is no line,
    /// and its bend there is too sharp for the curve check at the curve's size. It is imported
    /// split exactly into pieces the check passes, with no warning, and the outline extrudes to
    /// a valid solid of the drawn volume. g, a hook about 0.00007 mm across, and n's clearly
    /// curved cubics pass the check and stay one curve each. h's second cubic loops over the
    /// closing line, and its outline is the area it fills (decision 62).
    #[test]
    fn imported_cubic_outlines_extrude_to_valid_solids() {
        let svg = |path: &str| format!(r#"<svg width="2480px" height="3508px" viewBox="0 0 2480 3508"><path d="{path}"/></svg>"#);
        let splines = |g: &[Geom2]| g.iter().filter(|g| matches!(g, Geom2::Spline { .. })).count();

        let g = "M200 200 L2000 200 L2000 1500 L1000.0001 1500 C 1000.0002 1500.0001, 1000.0001 1500.0002, 1000 1500.0001 L200 1500 Z";
        let d = read_svg_drawing(&svg(g)).unwrap();
        assert_eq!(splines(&d.geometry), 1);
        assert!(d.warnings.is_empty());

        // Expected volumes from integrating (x dy - y dx)/2 exactly over the line and cubic
        // polynomials, times (25.4/96)^2 and the 2 mm depth.
        let e =
            "M200 200 L2000 200 L2000 1500 C 1990 1500.01, 1980 1500.02, 1900 1500.03 C 1899.99 1500.031, 1899.98 1500.032, 1800 1500 L200 1500 Z";
        let f = "M200 200 L2000 200 C 2100 200, 2200 300, 2200 400 C 2200.001 400.002, 2200.002 400.001, 2200 500 L2000 1500 L200 1500 Z";
        // n: a second cubic that leaves the first's end and comes back 0.01 short of it, a thin
        // notch right of x = 1000 (x = 1000 + 150 t (1 - t)), its upper side first, so it crosses
        // neither itself, the first cubic (y >= 1500) nor the closing line (x <= 1000).
        let n = "M200 200 L2000 200 L2000 1500 C 1500 1500, 1200 1600, 1000 1500 C 1050 1495, 1050 1490, 1000 1499.99 L200 1500 Z";
        // h: the second cubic, ending 0.01 short of the first's end, crosses the closing line at
        // t 0.0000666828 (x 999.97999917) and 0.3323397997 (x 977.76842704) and the first cubic
        // at its own t 0.9999333433 (the first's 0.9999666789, x 1000.01999300): a lobe above the
        // closing line that the path winds round no times (empty, a notch in the outline) and one
        // below it wound round backwards (filled, at nonzero as at evenodd), meeting the rest
        // of the outline only at those three points. The pin built the signed area, the lower
        // lobe counted negative (330664.92026605903 mm^3); filled, the lobe's 592.96301247771
        // px^2 counts once more instead: the signed area 2361745.85 px^2 plus twice the lobe's,
        // times (25.4/96)^2 and the depth. The crossings to 80 digits (bisection on the line's
        // cubic in rationals, Newton on the two cubics) and the same exact integration over the
        // pieces between them, which reproduces the signed area to the digit.
        let h = "M200 200 L2000 200 L2000 1500 C 1500 1500, 1200 1600, 1000 1500 C 900 1450, 1100 1600, 1000 1499.99 L200 1500 Z";
        for (name, path, volume, regions) in
            [("e", e, 327620.81656275195, 1), ("f", f, 348691.6294241992, 1), ("n", n, 330764.66595030384, 1), ("h", h, 330830.96020404953, 2)]
        {
            let d = read_svg_drawing(&svg(path)).unwrap();
            assert!(d.warnings.is_empty(), "{name}: {:?}", d.warnings);
            if name == "n" {
                assert_eq!(splines(&d.geometry), 2);
            } else if name != "h" {
                // The refused cubic is now more than one piece.
                assert!(d.geometry.len() > 6, "{name}: {:?}", d.geometry);
            }
            let (count, measured) = extruded(name, &d.geometry);
            assert_eq!(count, regions, "{name}: {:?}", d.geometry);
            assert!((measured - volume).abs() < 0.005, "{name}: {measured} against {volume}");
        }
    }

    /// Decision 58: a path that crosses itself comes in as the area its fill rule fills, its
    /// boundary simple loops of the exact pieces cut where they cross. Volumes are of the drawing
    /// extruded 2 mm, at 1 mm a unit.
    #[test]
    /// A filled path that crosses or touches itself but whose filled shape cannot be settled comes
    /// in as drawn with a warning naming it and why (decision 62), never silently: one that does
    /// not close, one with pieces running along each other, one through a curve kept with its own
    /// warning, one too large to check. A path that does not cross itself, and a crossing path
    /// that is not filled, come in as drawn with none.
    fn a_crossing_path_whose_fill_cannot_be_settled_comes_in_as_drawn_with_a_warning() {
        use crate::{FillUnsettled, FillWarning};
        let svg = |body: &str| format!(r#"<svg width="200mm" height="200mm" viewBox="0 0 200 200">{body}</svg>"#);
        let read = |body: &str| read_svg_drawing(&svg(body)).unwrap();
        let whys = |d: &SvgDrawing| d.fill_warnings.iter().map(|w| w.why).collect::<Vec<_>>();
        // A bow tie left open: its first and third sides cross at (5, 5) mm, but nothing closes
        // it, so its fill is not settled. Its three lines come in as drawn.
        let open = read(r#"<path d="M0 0 L10 10 L10 0 L0 10"/>"#);
        assert_eq!(open.geometry.len(), 3, "{:?}", open.geometry);
        assert_eq!(open.fill_warnings, [FillWarning { number: 1, at: Vec2::new(0.0, 0.0), why: FillUnsettled::Open }]);
        let said = open.fill_warnings[0].to_string();
        assert!(
            said.starts_with("the filled path from curve 1 of the drawing, at (0.0000, 0.0000) mm, ") && said.contains("comes in as drawn"),
            "{said}"
        );
        // Its third piece runs back along its first, (5, 0) to (2, 0) on (0, 0) to (10, 0).
        let along = read(r#"<path d="M0 0 L10 0 L10 5 L5 5 L5 0 L2 0 L2 -3 Z"/>"#);
        assert_eq!(whys(&along), [FillUnsettled::Overlap]);
        assert_eq!(along.geometry.len(), 7);
        // A closed path whose cubic stops and turns back on itself (the curve check refuses it,
        // as in `a_cubic_within_the_zone_tolerance_of_its_chord_is_a_line`) and is crossed by the
        // closing line: kept as drawn with its curve warning, and the fill warning.
        let kept = read(r#"<path d="M0 5 C-10 5 20 5 1 5 L5 0 L5 10 Z"/>"#);
        assert_eq!(kept.warnings.len(), 1, "{:?}", kept.warnings);
        assert_eq!(whys(&kept), [FillUnsettled::CurveKept]);
        // More than 4096 sides: too many to cross every pair, so whether it crosses itself is not
        // checked; it comes in as drawn, and says so.
        let n = 4100;
        let points: Vec<String> = (0..n)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                format!("{} {}", 100.0 + 90.0 * a.det_cos(), 100.0 + 90.0 * a.det_sin())
            })
            .collect();
        let many = read(&format!(r#"<polygon points="{}"/>"#, points.join(" ")));
        assert_eq!(whys(&many), [FillUnsettled::TooMany]);
        assert_eq!(many.geometry.len(), n);
        // No warning: an open path that does not cross itself, a closed one, and a crossing path
        // drawn only as a stroke.
        assert!(read(r#"<path d="M0 0 L10 0 L10 10"/>"#).fill_warnings.is_empty());
        assert!(read(r#"<path d="M0 0 L10 0 L10 10 Z"/>"#).fill_warnings.is_empty());
        assert!(read(r#"<path fill="none" stroke="black" d="M0 0 L10 10 L10 0 L0 10"/>"#).fill_warnings.is_empty());
        // A crossing path the import settles carries no warning either.
        assert!(read(r#"<path d="M0 0 L10 10 L10 0 L0 10 Z"/>"#).fill_warnings.is_empty());
    }

    #[test]
    fn a_self_crossing_path_comes_in_as_its_fill_rule_fills_it() {
        let svg = |body: &str| format!(r#"<svg width="200mm" height="200mm" viewBox="0 0 200 200">{body}</svg>"#);
        let read = |body: &str| read_svg_drawing(&svg(body)).unwrap();
        // A figure eight of two cubics that cross at their middles, (50, 0): x = 100 t^2 (3 - 2 t),
        // y = 150 t (1 - t) (1 - 2 t), and back. Its lobes are wound opposite ways, so its signed
        // area is 0; both are filled under both rules. Each lobe is 1875/2 (the exact integral of
        // (x dy - y dx) / 2 over the halves), 3750 mm^3 in all. The crossing is of two cubics.
        let eight = r#"M0 0 C0 50 100 -50 100 0 C100 50 0 -50 0 0 Z"#;
        for rule in ["nonzero", "evenodd"] {
            let d = read(&format!(r#"<path fill-rule="{rule}" d="{eight}"/>"#));
            assert_eq!(d.geometry.iter().filter(|g| matches!(g, Geom2::Spline { .. })).count(), 4, "{rule}: {:?}", d.geometry);
            let (regions, volume) = extruded(rule, &d.geometry);
            assert_eq!(regions, 2, "{rule}: {:?}", d.geometry);
            assert!((volume - 3750.0).abs() < 1e-6, "{rule}: {volume}");
        }

        // A pentagram over the convex pentagon (50, 0), (100, 40), (80, 100), (20, 100), (0, 40),
        // drawn through every second corner. Its centre is wound round twice: nonzero fills it,
        // evenodd leaves it out and the five points are five regions meeting at its corners. In
        // rationals, the star is 157245/49 and its centre pentagon (the edges' crossings) 48555/49,
        // which sum to the path's signed area 4200; so the volumes are 314490/49 and 217380/49,
        // apart by twice the centre's area.
        let star = "M50 0 L80 100 L0 40 L100 40 L20 100 Z";
        let filled = |rule: &str| extruded(rule, &read(&format!(r#"<path style="fill-rule: {rule}" d="{star}"/>"#)).geometry);
        let (nonzero, evenodd) = (filled("nonzero"), filled("evenodd"));
        assert_eq!((nonzero.0, evenodd.0), (1, 5));
        assert!((nonzero.1 - 314490.0 / 49.0).abs() < 1e-6, "{nonzero:?}");
        assert!((evenodd.1 - 217380.0 / 49.0).abs() < 1e-6, "{evenodd:?}");
        assert!((nonzero.1 - evenodd.1 - 2.0 * 48555.0 / 49.0).abs() < 1e-6);
        // The rule is inherited from a group, and a polygon is filled the same way.
        let grouped = read(&format!(r#"<g fill-rule="evenodd"><path d="{star}"/></g>"#));
        assert_eq!(extruded("grouped", &grouped.geometry).0, 5);
        let polygon = read(r#"<g style="fill-rule:evenodd"><polygon points="50 0 80 100 0 40 100 40 20 100"/></g>"#);
        assert_eq!(extruded("polygon", &polygon.geometry).0, 5);

        // A bow tie crossing at (20, 20), lobes of 400 each, with a circle of radius 4 about
        // (32, 20) in its right lobe drawn the other way round as two arcs: wound round no times,
        // a hole under both rules. (800 - 16 pi) 2 mm^3.
        let tie = "M0 0 L40 40 L40 0 L0 40 Z M36 20 A4 4 0 0 1 28 20 A4 4 0 0 1 36 20 Z";
        let expected = (800.0 - 16.0 * std::f64::consts::PI) * 2.0;
        for rule in ["nonzero", "evenodd"] {
            let d = read(&format!(r#"<path fill-rule="{rule}" d="{tie}"/>"#));
            assert_eq!(d.geometry.iter().filter(|g| matches!(g, Geom2::Arc { .. })).count(), 2, "{rule}: {:?}", d.geometry);
            let (regions, volume) = extruded(rule, &d.geometry);
            assert_eq!(regions, 2, "{rule}");
            assert!((volume - expected).abs() < 1e-6, "{rule}: {volume} against {expected}");
        }

        // A path that is not filled is its outline, as drawn: the star's five lines.
        let stroked = read(&format!(r#"<path fill="none" stroke="black" d="{star}"/>"#));
        assert_eq!(stroked.geometry.len(), 5, "{:?}", stroked.geometry);
        let inherited = read(&format!(r#"<g style="fill:none"><path d="{star}"/></g>"#));
        assert_eq!(inherited.geometry.len(), 5, "{:?}", inherited.geometry);
    }

    /// Decision 54 holds for a sketch's own outline: a loop that crosses itself reaching the
    /// kernel is refused, never built by its signed area. Only an SVG's path is read by its fill
    /// rule (decision 62).
    #[test]
    fn an_outline_that_crosses_itself_is_refused_outside_svg_import() {
        use solidcraft_values::{Loop2, Plane, Region2, Seg2};
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let corners = [p(0.0, 0.0), p(40.0, 40.0), p(40.0, 0.0), p(0.0, 40.0)];
        let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        assert!(solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, 2.0).is_err());
    }

    /// #9641: a file with nothing to import says why (an embedded picture, shapes from another
    /// file, not an SVG at all), and SVG files saved as UTF-16 or with a byte-order mark read.
    #[test]
    fn a_drawing_with_nothing_to_import_says_why() {
        let picture = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="64" height="64">
            <defs><pattern id="p"><use xlink:href="#i"/></pattern><image id="i" width="64" height="64" xlink:href="data:image/png;base64,iVBORw0KGgo="/></defs>
            <rect width="0" height="0" fill="url(#p)"/></svg>"##;
        assert!(read_svg(picture).unwrap().is_empty());
        let why = svg_nothing_to_import(picture);
        assert!(why.contains("embedded picture") && why.contains("Canvas"), "{why}");
        let external = r#"<svg xmlns="http://www.w3.org/2000/svg"><use href="shapes.svg#logo"/></svg>"#;
        assert!(svg_nothing_to_import(external).contains("another file"), "{}", svg_nothing_to_import(external));
        assert!(svg_nothing_to_import("<html><body>Not found</body></html>").contains("not an SVG drawing"));
        assert!(svg_nothing_to_import("<svg><g/></svg>").contains("no shapes"));

        let square = r#"<?xml version="1.0" encoding="UTF-16"?><svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(square.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(square.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        let bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(square.bytes()).collect();
        for bytes in [le, be, bom, square.as_bytes().to_vec()] {
            let text = decode_svg(&bytes).unwrap();
            assert_eq!(read_svg(&text).unwrap().len(), 4, "{bytes:?}");
        }
        let gz = decode_svg(&[0x1f, 0x8b, 8, 0, 0, 0]).unwrap_err().to_string();
        assert!(gz.contains("gzip"), "{gz}");
        for bytes in [&[0xFF, 0xFE, 0x3C][..], &[0xFE, 0xFF, 0xD8, 0x00][..], &[][..]] {
            assert!(decode_svg(bytes).is_ok());
        }
    }

    /// SVG 1.1, 9.2: `rx` and `ry` round a rectangle's corners. Each stands in for the other where
    /// only one is given, and neither is more than half the side it runs along.
    #[test]
    fn a_rect_with_corner_radii_has_rounded_corners() {
        let read = |rect: &str| read_svg(&format!(r#"<svg width="100mm" height="50mm" viewBox="0 0 100 50">{rect}</svg>"#)).unwrap();
        let p = Vec2::new;
        let near = |a: Vec2, b: Vec2| a.dist(b) < 1e-9;
        // The four sides in turn, each followed by the corner it ends at; y is flipped.
        let sides =
            [(p(15.0, -10.0), p(45.0, -10.0)), (p(50.0, -15.0), p(50.0, -25.0)), (p(45.0, -30.0), p(15.0, -30.0)), (p(10.0, -25.0), p(10.0, -15.0))];
        let centres = [p(45.0, -15.0), p(45.0, -25.0), p(15.0, -25.0), p(15.0, -15.0)];
        for radii in [r#"rx="5""#, r#"ry="5""#, r#"rx="5" ry="5""#] {
            let g = read(&format!(r#"<rect x="10" y="10" width="40" height="20" {radii}/>"#));
            assert_eq!(g.len(), 8, "{radii}: {g:?}");
            for i in 0..4 {
                let (from, to) = sides[i];
                assert!(matches!(g[2 * i], Geom2::Line(a, b) if near(a, from) && near(b, to)), "{radii}: side {i} of {g:?}");
                // An arc runs anticlockwise from `a` to `b`: here from the next side back to this one.
                let next = sides[(i + 1) % 4].0;
                assert!(
                    matches!(g[2 * i + 1], Geom2::Arc { c, a, b } if near(c, centres[i]) && near(a, next) && near(b, to)),
                    "{radii}: corner {i} of {g:?}"
                );
            }
        }
        // A radius is a length like the others: it may carry a unit, and in percent `rx` is of
        // the viewport's width and `ry` of its height. Each of these is the same rectangle.
        let bare = |body: &str| read_svg(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#)).unwrap();
        for g in [
            bare(r#"<rect x="10mm" y="10mm" width="40mm" height="20mm" rx="5mm"/>"#),
            bare(r#"<rect x="1cm" y="1cm" width="4cm" height="2cm" rx="0.5cm" ry="5mm"/>"#),
            read(r#"<rect x="10" y="10" width="40" height="20" rx="5%" ry="10%"/>"#),
        ] {
            assert_eq!(g.len(), 8, "{g:?}");
            for i in 0..4 {
                let (from, to) = sides[i];
                assert!(matches!(g[2 * i], Geom2::Line(a, b) if near(a, from) && near(b, to)), "side {i} of {g:?}");
                assert!(matches!(g[2 * i + 1], Geom2::Arc { c, .. } if near(c, centres[i])), "corner {i} of {g:?}");
            }
        }
        // Radii of half the sides leave no straight side: a square becomes a circle in four arcs.
        let g = read(r#"<rect x="10" y="10" width="20" height="20" rx="10"/>"#);
        assert_eq!(g.len(), 4, "{g:?}");
        assert!(g.iter().all(|x| matches!(x, Geom2::Arc { c, a, .. } if near(*c, p(20.0, -20.0)) && (a.dist(*c) - 10.0).abs() < 1e-9)), "{g:?}");
        // A radius of more than half its side is half its side: `rx` of 30 on a width of 40 is 20,
        // so the top and bottom have no straight part and the outline starts at the top's middle.
        let g = read(r#"<rect x="10" y="10" width="40" height="20" rx="30" ry="4"/>"#);
        let lines: Vec<&Geom2> = g.iter().filter(|x| matches!(x, Geom2::Line(..))).collect();
        assert!(
            matches!(lines[..], [Geom2::Line(a, b), Geom2::Line(c, d)] if near(*a, p(50.0, -14.0)) && near(*b, p(50.0, -26.0)) && near(*c, p(10.0, -26.0)) && near(*d, p(10.0, -14.0))),
            "{g:?}"
        );
        assert!(
            matches!(g.first(), Some(Geom2::Spline { pts, control: true, degree: 3 }) if pts.first().is_some_and(|q| near(*q, p(30.0, -10.0)))),
            "{g:?}"
        );
        assert!(
            matches!(g.last(), Some(Geom2::Spline { pts, control: true, degree: 3 }) if pts.last().is_some_and(|q| near(*q, p(30.0, -10.0)))),
            "{g:?}"
        );
        // No radius, a radius of nothing along one side, and a negative one (an error in SVG)
        // leave the corners square.
        let square = vec![
            Geom2::Line(p(10.0, -10.0), p(50.0, -10.0)),
            Geom2::Line(p(50.0, -10.0), p(50.0, -30.0)),
            Geom2::Line(p(50.0, -30.0), p(10.0, -30.0)),
            Geom2::Line(p(10.0, -30.0), p(10.0, -10.0)),
        ];
        for radii in ["", r#"rx="0" ry="5""#, r#"rx="5" ry="0""#, r#"rx="-5""#] {
            assert_eq!(read(&format!(r#"<rect x="10" y="10" width="40" height="20" {radii}/>"#)), square, "{radii}");
        }
    }

    /// #11039: shapes a file only defines (`defs`, `clipPath`, `mask`, `symbol`, `marker`,
    /// `pattern`) or hides (`display: none`) are not drawn by a browser, so they are not imported.
    #[test]
    fn shapes_a_file_only_defines_or_hides_are_not_imported() {
        let doc = |body: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="30" height="30"/>{body}</svg>"#
            )
        };
        for body in [
            "",
            r#"<defs><clipPath id="c"><circle cx="20" cy="20" r="10"/></clipPath></defs>"#,
            r#"<defs><mask id="m"><circle cx="20" cy="20" r="10"/></mask></defs>"#,
            r#"<defs><symbol id="s"><circle cx="20" cy="20" r="10"/></symbol></defs>"#,
            r#"<defs><circle id="d" cx="20" cy="20" r="10"/><text x="1" y="1">A</text></defs>"#,
            r#"<clipPath id="c"><g><circle cx="20" cy="20" r="10"/></g></clipPath>"#,
            r#"<marker id="k"><path d="M0 0 L5 5"/></marker><pattern id="p"><line x1="0" y1="0" x2="5" y2="5"/></pattern>"#,
            r#"<circle cx="20" cy="20" r="10" style="display:none"/>"#,
            r#"<circle cx="20" cy="20" r="10" style="fill: red; display : none !important"/>"#,
            r#"<g display="none"><circle cx="20" cy="20" r="10"/><g><line x1="0" y1="0" x2="5" y2="5"/></g></g>"#,
            r#"<g transform="scale(1e308)" display="none"><circle r="5"/></g>"#,
        ] {
            let g = read_svg(&doc(body)).unwrap();
            assert_eq!(g.len(), 4, "{body}: {g:?}");
        }
        // What follows a skipped part still reads, and a shape that is merely styled still draws.
        let g = read_svg(&doc(r#"<defs><circle r="1"/></defs><g style="display:inline"><circle cx="20" cy="20" r="10"/></g>"#)).unwrap();
        assert_eq!(g.len(), 5, "{g:?}");
    }

    /// `visibility` hides an element's own drawing but not its contents, and a descendant can show
    /// again what its parent hides (SVG 1.1, 11.5); a reference inherits the reference's value.
    #[test]
    fn hidden_visibility_is_not_imported_and_a_descendant_can_show_again() {
        let doc = |body: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="30" height="30"/><defs><circle id="d" cx="20" cy="20" r="3"/></defs>{body}</svg>"##
            )
        };
        for body in [
            r#"<circle cx="20" cy="20" r="10" visibility="hidden"/>"#,
            r#"<circle cx="20" cy="20" r="10" style="fill: red; visibility : collapse"/>"#,
            // An explicit `inherit` in `style` takes the parent's value, whatever the attribute says.
            r#"<g visibility="hidden"><circle cx="20" cy="20" r="10" visibility="visible" style="visibility:inherit"/></g>"#,
            // A later declaration of the same weight wins; one that is not valid is dropped.
            r#"<circle cx="20" cy="20" r="10" style="visibility:visible;visibility:hidden;visibility:nonsense"/>"#,
            r#"<g visibility="hidden"><circle cx="20" cy="20" r="10"/><g><line x1="0" y1="0" x2="5" y2="5"/></g></g>"#,
            r#"<circle cx="20" cy="20" r="10" visibility="visible" style="visibility:hidden"/>"#,
            r##"<use href="#d" visibility="hidden"/>"##,
            r#"<text x="1" y="1" visibility="hidden">A</text>"#,
        ] {
            assert_eq!(read_svg(&doc(body)).unwrap().len(), 4, "{body}");
        }
        for body in [
            r#"<g visibility="hidden"><circle cx="20" cy="20" r="10" visibility="visible"/></g>"#,
            r#"<circle cx="20" cy="20" r="10" visibility="inherit"/>"#,
            r#"<circle cx="20" cy="20" r="10" style="visibility:hidden;visibility:inherit"/>"#,
            // An `!important` declaration beats a later normal one.
            r#"<circle cx="20" cy="20" r="10" style="visibility:visible!important;visibility:hidden"/>"#,
            r#"<g visibility="hidden"><circle cx="20" cy="20" r="10" style="visibility:hidden;visibility:visible !important"/></g>"#,
            r##"<g visibility="hidden"><use href="#d" visibility="visible"/></g>"##,
            r#"<g style="visibility:hidden"><g><circle cx="20" cy="20" r="10" style="visibility:visible"/></g></g>"#,
        ] {
            assert_eq!(read_svg(&doc(body)).unwrap().len(), 5, "{body}");
        }
    }

    /// A `text` element's characters are all of its character data. XML hands a reference in it
    /// (`&amp;`, `&#65;`) and a CDATA section over apart from the text around them, and each is
    /// part of the text. An element with no characters draws no text, whatever another holds.
    #[test]
    fn a_text_keeps_the_characters_its_references_stand_for() {
        let texts = |body: &str| -> Vec<String> {
            read_svg(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#))
                .unwrap()
                .into_iter()
                .filter_map(|g| if let Geom2::Text { text, .. } = g { Some(text) } else { None })
                .collect()
        };
        assert_eq!(texts(r#"<text x="0" y="0">R&amp;D &lt;1&gt;</text>"#), ["R&D <1>"]);
        assert_eq!(texts(r#"<text x="0" y="0">&#65;B&#x43; d &quot;e&apos;</text>"#), ["ABC d \"e'"]);
        assert_eq!(texts(r#"<text x="0" y="0">&lt;</text>"#), ["<"]);
        assert_eq!(texts(r#"<text x="0" y="0"><![CDATA[x < y]]></text>"#), ["x < y"]);
        assert_eq!(texts(r#"<text x="0" y="0">a<!-- not text -->b</text>"#), ["ab"]);
        assert_eq!(texts(r#"<text x="0" y="0"><tspan>5 &#xB5;m</tspan></text>"#), ["5 \u{b5}m"]);
        // A name only a document type could define is left out; the text around it stays.
        assert_eq!(texts(r#"<text x="0" y="0">a&unknown;b</text>"#), ["ab"]);
        // As before: the text is what comes before the first element in it, or else what that
        // element holds, and the space around it is not part of it.
        assert_eq!(texts("<text x=\"0\" y=\"0\">\n   Hi there \n</text>"), ["Hi there"]);
        assert_eq!(texts(r#"<text x="0" y="0">a<tspan>b</tspan>c</text>"#), ["a"]);
        assert_eq!(texts(r#"<text x="0" y="0"> <tspan>ab</tspan><tspan>cd</tspan></text>"#), ["ab"]);
        // An element with no characters draws no text: not a description's, nor a later title's.
        assert_eq!(texts(r#"<text x="5" y="5"></text><desc>made by hand</desc>"#), Vec::<String>::new());
        assert_eq!(texts(r#"<text x="5" y="5"/><g><title>a group</title></g>"#), Vec::<String>::new());
        assert_eq!(texts(r#"<text x="5" y="5"> </text><text x="9" y="9">second</text>"#), ["second"]);
        // What a hidden element holds is no part of the text, and does not end it.
        assert_eq!(texts(r#"<text x="0" y="0"><tspan display="none">&amp;</tspan>shown</text>"#), ["shown"]);
        assert_eq!(texts(r#"<text x="0" y="0"><tspan display="none">hidden</tspan>shown &amp; read</text>"#), ["shown & read"]);
        // Space before the first character is not kept, so a long run of it is not gone through
        // again at every element that follows.
        let mut run = TextRun::default();
        for piece in [" ", "\n\t ", "  "] {
            run.add(piece);
            assert!(!run.has_text() && run.characters.is_empty());
        }
        run.add(" a ");
        run.add(" ");
        assert!(run.has_text() && run.characters == " a  ");
        let spaced = format!(r#"<text x="0" y="0">{}{}late</text>"#, " ".repeat(200_000), "<tspan/>".repeat(20_000));
        assert_eq!(texts(&spaced), ["late"]);
        // A text with a reference in it stands where its element puts it, like any other.
        let g = read_svg(r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><text x="2" y="3" font-size="1">&gt;</text></svg>"#).unwrap();
        assert!(matches!(&g[..], [Geom2::Text { text, at, .. }] if text == ">" && at.dist(Vec2::new(2.0, -3.0)) < 1e-9), "{g:?}");
    }

    /// A template's field is named by the first of its attributes that is not blank, a blank field is
    /// kept to fill in, and the texts with characters after their first run are counted. Any other
    /// reading draws no empty text.
    #[test]
    fn a_templates_fields_keep_blanks_and_count_unread_runs() {
        let doc = |body: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:freecad="f">{body}</svg>"#);
        let body = r#"<text x="0" y="0" data-field=" " freecad:editable="title">T</text><text x="0" y="5" data-field="project"/><text x="0" y="9" data-field="date"></text><text x="0" y="12">ACME <tspan>LTD</tspan></text><text x="0" y="15"><tspan>A</tspan><tspan>B</tspan></text><text x="0" y="18"><tspan display="none">x</tspan>one</text><text x="0" y="21">C<tspan>&amp;</tspan></text><text x="0" y="24">D<tspan>&#x20;</tspan></text>"#;
        let (g, fields, unread) = read_svg_with_fields(&doc(body)).unwrap();
        let texts: Vec<&str> = g.iter().filter_map(|g| if let Geom2::Text { text, .. } = g { Some(text.as_str()) } else { None }).collect();
        assert_eq!(texts, ["T", "", "", "ACME", "A", "one", "C", "D"]);
        assert_eq!(fields.iter().map(|(at, name)| (*at, name.as_str())).collect::<Vec<_>>(), [(0, "title"), (1, "project"), (2, "date")]);
        assert_eq!(unread, 3, "a reference counts as characters do, and one that stands for space does not");
        assert!(read_svg(&doc(r#"<text x="0" y="5" data-field="project"/><text data-field="date"></text>"#)).unwrap().is_empty());
    }

    /// #15538: a file that draws its shapes through a reference (a `use` element pointing at a
    /// shape in `defs`, as Silhouette Studio exports it) draws them, so they are imported, where
    /// the reference stands; a shape the file only defines is still not imported (#11039).
    #[test]
    fn a_shape_the_file_draws_through_a_reference_is_imported() {
        let doc = |body: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"##
            )
        };
        let defs = r##"<defs><path id="drawn" d="M0 0 L10 10"/><circle id="only_defined" cx="50" cy="50" r="5"/></defs>"##;
        // The line the file draws through the reference, at the place the reference stands.
        let g = read_svg(&doc(&format!(r##"{defs}<g><use xlink:href="#drawn" x="20" y="30"/></g>"##))).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(matches!(g[0], Geom2::Line(a, b) if a.dist(Vec2::new(20.0, -30.0)) < 1e-9 && b.dist(Vec2::new(30.0, -40.0)) < 1e-9), "{g:?}");
        // The same reference with the `href` of SVG 2, and one inside a transformed group.
        let g = read_svg(&doc(&format!(r##"{defs}<use href="#drawn"/>"##))).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        let g = read_svg(&doc(&format!(r##"{defs}<g transform="translate(10 20)"><use xlink:href="#drawn"/></g>"##))).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(matches!(g[0], Geom2::Line(a, b) if a.dist(Vec2::new(10.0, -20.0)) < 1e-9 && b.dist(Vec2::new(20.0, -30.0)) < 1e-9), "{g:?}");
        // A reference to a group draws the shapes of the group.
        let g = read_svg(&doc(r##"<defs><g id="group"><rect x="1" y="2" width="3" height="4"/></g></defs><use xlink:href="#group"/>"##)).unwrap();
        assert_eq!(g.len(), 4, "{g:?}");
        // A shape the file only defines and never draws is still not imported (#11039).
        let g = read_svg(&doc(defs)).unwrap();
        assert!(g.is_empty(), "{g:?}");
        // A reference that points at nothing, or at a shape the file hides, draws nothing.
        let g = read_svg(&doc(r##"<use xlink:href="#nowhere"/>"##)).unwrap();
        assert!(g.is_empty(), "{g:?}");
        let g = read_svg(&doc(r##"<defs><path id="hidden" display="none" d="M0 0 L10 10"/></defs><use xlink:href="#hidden"/>"##)).unwrap();
        assert!(g.is_empty(), "{g:?}");
        // A reference that leads back to itself is not read twice.
        let g = read_svg(&doc(r##"<defs><g id="loop"><use xlink:href="#loop"/><path d="M0 0 L1 1"/></g></defs><use xlink:href="#loop"/>"##)).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        // A shape a reference draws past the range of `f64` is refused, as it is without one.
        match read_svg(&doc(r##"<defs><path id="big" transform="scale(1e308)" d="M0 0 L10 10"/></defs><use xlink:href="#big"/>"##)) {
            Err(IoError::Invalid(m)) => assert!(m.contains("out of range"), "{m}"),
            other => panic!("expected an out-of-range error, got {other:?}"),
        }
    }

    /// #15538: a reference that nests deeper than the reader follows is refused with a clear
    /// error, not read half way and reported as a drawing that is complete.
    #[test]
    fn a_reference_that_nests_too_deeply_is_refused() {
        let chain = |n: usize| {
            let mut defs = String::new();
            for i in 1..n {
                defs.push_str(&format!(r##"<g id="d{i}"><use href="#d{}"/></g>"##, i + 1));
            }
            defs.push_str(&format!(r#"<g id="d{n}"><path d="M0 0 L1 1"/></g>"#));
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><defs>{defs}</defs><use href="#d1"/></svg>"##
            )
        };
        // A chain the reader follows is read to its end.
        let g = read_svg(&chain(MAX_USE_DEPTH)).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        // One deeper is refused: the drawing would be incomplete, and it says so.
        match read_svg(&chain(MAX_USE_DEPTH + 1)) {
            Err(IoError::Invalid(m)) => assert!(m.contains("too complex"), "{m}"),
            other => panic!("expected a complexity error, got {other:?}"),
        }
    }

    /// #15538: a file that nests deeper than the reader reads is refused when the elements its
    /// references point at are indexed, so that the stack of open elements cannot grow without
    /// end.
    #[test]
    fn a_file_nested_too_deeply_is_refused() {
        let deep = format!(r##"<svg xmlns="http://www.w3.org/2000/svg"><use href="#nowhere"/>{}</svg>"##, "<g>".repeat(MAX_DEPTH + 10));
        match read_svg(&deep) {
            Err(IoError::Invalid(m)) => assert!(m.contains("to index its references"), "{m}"),
            other => panic!("expected a nesting error, got {other:?}"),
        }
    }

    /// #15538: a symbol a reference points at is drawn where the reference stands, even when the
    /// symbol hides itself: it is the reference that draws it. The reference, and the shapes the
    /// symbol draws, still honour their own `display: none`.
    #[test]
    fn a_referenced_symbol_is_drawn_even_when_it_hides_itself() {
        let doc =
            |body: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"##);
        let symbol = r##"<defs><symbol id="s" display="none"><path d="M0 0 L10 10"/></symbol></defs>"##;
        // The symbol hides itself, the reference draws it: it is drawn.
        let g = read_svg(&doc(&format!(r##"{symbol}<use href="#s"/>"##))).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(matches!(g[0], Geom2::Line(a, b) if a.dist(Vec2::new(0.0, 0.0)) < 1e-9 && b.dist(Vec2::new(10.0, -10.0)) < 1e-9), "{g:?}");
        // The reference hides itself: nothing is drawn.
        let g = read_svg(&doc(&format!(r##"{symbol}<use href="#s" display="none"/>"##))).unwrap();
        assert!(g.is_empty(), "{g:?}");
        // A shape the symbol draws that hides itself is left out.
        let g =
            read_svg(&doc(r##"<defs><symbol id="s"><path d="M0 0 L10 10" display="none"/><path d="M0 0 L5 5"/></symbol></defs><use href="#s"/>"##))
                .unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
    }

    /// #15538: a reference that gives no size gives the element it points at the viewport it
    /// stands in (SVG 1.1 gives an unsized instance 100% dimensions); a size in percent is that
    /// share of the viewport, and a size in user units is what it says.
    #[test]
    fn a_reference_without_a_size_is_drawn_in_the_containing_viewport() {
        let doc =
            |body: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"##);
        let symbol = r##"<defs><symbol id="s" viewBox="0 0 10 10"><path d="M0 0 L10 0"/></symbol></defs>"##;
        let line = |body: &str| {
            let g = read_svg(&doc(body)).unwrap();
            match g.as_slice() {
                [Geom2::Line(a, b)] => b.dist(*a),
                other => panic!("expected one line, got {other:?}"),
            }
        };
        // No size: the whole viewport, so the line is ten times the size the symbol declares.
        assert!((line(&format!(r##"{symbol}<use href="#s"/>"##)) - 100.0).abs() < 1e-9);
        // Half the viewport, in percent.
        assert!((line(&format!(r##"{symbol}<use href="#s" width="50%"/>"##)) - 50.0).abs() < 1e-9);
        // A size in user units is what it says.
        assert!((line(&format!(r##"{symbol}<use href="#s" width="20" height="20"/>"##)) - 20.0).abs() < 1e-9);
    }

    /// SVG 1.1, 7.10: a shape's coordinate or length may carry a unit, and is then that many
    /// pixels (a pixel being one user unit), not that many user units; a percentage is that share
    /// of the viewport the shape stands in. A circle of `r="20mm"` is 20 mm in radius.
    #[test]
    fn a_shape_keeps_the_units_its_lengths_are_given_in() {
        let read = |body: &str| read_svg(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"##)).unwrap();
        let near = |a: Vec2, x: f64, y: f64| a.dist(Vec2::new(x, y)) < 1e-9;
        let g = read(r#"<circle cx="50mm" cy="30mm" r="20mm"/>"#);
        assert!(matches!(g[..], [Geom2::Circle(c, r)] if near(c, 50.0, -30.0) && (r - 20.0).abs() < 1e-9), "{g:?}");
        let g = read(r#"<line x1="1cm" y1="0" x2="1in" y2="72pt"/>"#);
        assert!(matches!(g[..], [Geom2::Line(a, b)] if near(a, 10.0, 0.0) && near(b, 25.4, -25.4)), "{g:?}");
        // 2pc is a third of an inch; 96px is an inch.
        let g = read(r#"<rect x="1cm" y="2pc" width="100mm" height="96px"/>"#);
        let top = -25.4 / 3.0;
        assert!(
            matches!(g[..], [Geom2::Line(a, b), Geom2::Line(_, c), ..] if near(a, 10.0, top) && near(b, 110.0, top) && near(c, 110.0, top - 25.4)),
            "{g:?}"
        );
        assert_eq!(g.len(), 4);
        let g = read(r#"<ellipse cx="1in" cy="0" rx="20mm" ry="10mm"/>"#);
        assert!(
            matches!(g[..], [Geom2::Ellipse { c, major, minor }] if near(c, 25.4, 0.0) && (major.dist(c) - 20.0).abs() < 1e-3 && (minor - 10.0).abs() < 1e-3),
            "{g:?}"
        );
        let g = read(r#"<text x="10mm" y="20mm" font-size="10mm">A</text>"#);
        assert!(matches!(&g[..], [Geom2::Text { at, height, .. }] if near(*at, 10.0, -20.0) && (height - 7.0).abs() < 1e-9), "{g:?}");
        let symbol = r##"<defs><symbol id="s" viewBox="0 0 10 10"><path d="M0 0 L10 0"/></symbol></defs>"##;
        let g = read(&format!(r##"{symbol}<use href="#s" x="10mm" y="1cm" width="50mm" height="50mm"/>"##));
        assert!(matches!(g[..], [Geom2::Line(a, b)] if near(a, 10.0, -10.0) && near(b, 60.0, -10.0)), "{g:?}");
        // A plain number and a number of pixels are what they were: 96 to the inch.
        for x2 in ["96", "96px", " 96 ", "9.6e1"] {
            let g = read(&format!(r#"<line x1="0" y1="0" x2="{x2}" y2="0"/>"#));
            assert!(matches!(g[..], [Geom2::Line(a, b)] if a == Vec2::ZERO && b == Vec2::new(96.0 * PX_MM, 0.0)), "{x2}: {g:?}");
        }
        // A unit is a number of pixels, so a `viewBox` scales it like any other length: here a
        // user unit is 2 mm, and an inch is 96 of them.
        let g = read_svg(r#"<svg width="100mm" height="100mm" viewBox="0 0 50 50"><circle cx="25" cy="25" r="1in"/></svg>"#).unwrap();
        assert!(matches!(g[..], [Geom2::Circle(c, r)] if near(c, 50.0, -50.0) && (r - 192.0).abs() < 1e-9), "{g:?}");
        // A file read at another resolution keeps the lengths that carry their own unit.
        let g =
            read_svg_drawing_at(r#"<svg><line x1="0" y1="0" x2="1in" y2="0"/><line x1="0" y1="0" x2="0" y2="72"/></svg>"#, 72.0).unwrap().geometry;
        assert!(matches!(g[..], [Geom2::Line(_, b), Geom2::Line(_, d)] if near(b, 25.4, 0.0) && near(d, 0.0, -25.4)), "{g:?}");
        // A percentage is of the viewport: of its width along x, of its height along y.
        let sized = |body: &str| read_svg(&format!(r##"<svg width="200mm" height="100mm" viewBox="0 0 200 100">{body}</svg>"##)).unwrap();
        let g = sized(r#"<rect x="25%" y="50%" width="50%" height="50%"/>"#);
        assert!(
            matches!(g[..], [Geom2::Line(a, b), Geom2::Line(_, c), ..] if near(a, 50.0, -50.0) && near(b, 150.0, -50.0) && near(c, 150.0, -100.0)),
            "{g:?}"
        );
        let g = sized(r#"<line x1="0%" y1="100%" x2="100%" y2="0%"/>"#);
        assert!(matches!(g[..], [Geom2::Line(a, b)] if near(a, 0.0, -100.0) && near(b, 200.0, 0.0)), "{g:?}");
        // A radius in percent is of the viewport's diagonal over the square root of two.
        let g = read_svg(r#"<svg width="300mm" height="400mm" viewBox="0 0 300 400"><circle cx="50%" cy="50%" r="50%"/></svg>"#).unwrap();
        assert!(matches!(g[..], [Geom2::Circle(c, r)] if near(c, 150.0, -200.0) && (r - 250.0 / std::f64::consts::SQRT_2).abs() < 1e-9), "{g:?}");
        // A nested `svg` is the viewport of what it holds; after it, the outer one counts again.
        let g = sized(r#"<svg width="100" height="50"><line x1="0" y1="0" x2="100%" y2="100%"/></svg><line x1="0" y1="0" x2="100%" y2="100%"/>"#);
        assert!(matches!(g[..], [Geom2::Line(_, b), Geom2::Line(_, d)] if near(b, 100.0, -50.0) && near(d, 200.0, -100.0)), "{g:?}");
        // Its own size in percent is of the viewport it stands in, and one without a size has
        // all of that.
        let g = sized(r#"<svg width="25%" height="50%"><svg><line x1="0" y1="0" x2="100%" y2="100%"/></svg></svg>"#);
        assert!(matches!(g[..], [Geom2::Line(_, b)] if near(b, 50.0, -50.0)), "{g:?}");
        // What a referenced element holds stands in the element's own user units: in a symbol
        // whose `viewBox` is 10 wide, drawn 20 wide, `100%` is 10 of its units, which is 20 here.
        let wide = r##"<defs><symbol id="w" viewBox="0 0 10 10"><line x1="0" y1="0" x2="100%" y2="0"/></symbol></defs>"##;
        let g = sized(&format!(r##"{wide}<use href="#w" width="20" height="20"/>"##));
        assert!(matches!(g[..], [Geom2::Line(a, b)] if near(a, 0.0, 0.0) && near(b, 20.0, 0.0)), "{g:?}");
    }

    /// SVG 1.1, 7.9 and 14.3.3: a nested `svg` is a viewport placed at its `x` and `y`, `width`
    /// by `height`, with its `viewBox` scaled to fit and centred in it; one of no size draws nothing.
    #[test]
    fn a_nested_svg_is_drawn_in_the_box_it_gives_itself() {
        // A user unit of the outer drawing is a millimetre; y is flipped.
        let read = |body: &str| read_svg(&format!(r#"<svg width="200mm" height="100mm" viewBox="0 0 200 100">{body}</svg>"#)).unwrap();
        let near = |a: Vec2, x: f64, y: f64| a.dist(Vec2::new(x, y)) < 1e-9;
        let line = |g: &[Geom2]| match g {
            [Geom2::Line(a, b)] => Some((*a, *b)),
            _ => None,
        };
        // Placed at (10, 20), its 10 units drawn 40 wide: four to the unit.
        let g = read(r#"<svg x="10" y="20" width="40" height="40" viewBox="0 0 10 10"><line x1="0" y1="0" x2="10" y2="10"/></svg>"#);
        assert!(line(&g).is_some_and(|(a, b)| near(a, 10.0, -20.0) && near(b, 50.0, -60.0)), "{g:?}");
        // A box wider than its `viewBox` keeps the shape: two to the unit, centred along x.
        let g = read(r#"<svg width="40" height="20" viewBox="0 0 10 10"><line x1="0" y1="0" x2="10" y2="0"/></svg>"#);
        assert!(line(&g).is_some_and(|(a, b)| near(a, 10.0, 0.0) && near(b, 30.0, 0.0)), "{g:?}");
        // The `viewBox`'s corner is drawn at the box's; `x` in percent is of the outer viewport.
        let g = read(r#"<svg x="50%" width="10" height="10" viewBox="5 5 10 10"><line x1="5" y1="5" x2="15" y2="5"/></svg>"#);
        assert!(line(&g).is_some_and(|(a, b)| near(a, 100.0, 0.0) && near(b, 110.0, 0.0)), "{g:?}");
        // Without a `viewBox` its contents keep their units and are moved to `x` and `y`, and a
        // nested one inside it is placed from there.
        let g = read(r#"<svg x="10" y="10"><svg x="5" y="5"><line x1="0" y1="0" x2="1" y2="0"/></svg></svg>"#);
        assert!(line(&g).is_some_and(|(a, b)| near(a, 15.0, -15.0) && near(b, 16.0, -15.0)), "{g:?}");
        // What follows it is drawn in the outer drawing's units again.
        let g = read(r#"<svg x="10" y="20" width="40" height="40" viewBox="0 0 10 10"/><line x1="0" y1="0" x2="10" y2="10"/>"#);
        assert!(line(&g).is_some_and(|(a, b)| near(a, 0.0, 0.0) && near(b, 10.0, -10.0)), "{g:?}");
        // A box of no size, or a `viewBox` of no size, holds nothing.
        for svg in [r#"<svg width="0" height="40">"#, r#"<svg width="40" height="40" viewBox="0 0 0 10">"#] {
            let g = read(&format!(r#"{svg}<line x1="0" y1="0" x2="10" y2="10"/></svg>"#));
            assert!(g.is_empty(), "{svg}: {g:?}");
        }
    }

    /// SVG 1.1, 7.8: a nested `svg` or a `symbol` fits its `viewBox` to its box as its
    /// `preserveAspectRatio` says: `none` stretches it, `meet` fits it inside, `slice` covers the
    /// box, each aligned at the start, the middle or the end along x and y.
    /// A skew slants a text's up direction without raising its letters: the height is measured
    /// square to the baseline.
    #[test]
    fn skewed_text_keeps_its_height_above_the_baseline() {
        // The last is a baseline far shorter than any tolerance on a length.
        for transform in ["", "skewX(45)", "matrix(1e-10 0 0 1 0 0)"] {
            let g = read_svg(&format!(
                r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><text x="1" y="5" font-size="1" transform="{transform}">A</text></svg>"#
            ))
            .unwrap();
            let height = match g.as_slice() {
                [Geom2::Text { height, .. }] => *height,
                other => panic!("{transform}: expected one text, got {other:?}"),
            };
            assert!((height - 0.7).abs() < 1e-9, "{transform}: {height}");
        }
    }

    /// SVG 1.1, 10.10: a text's size comes from its own `style` (as Inkscape writes it), else its
    /// `font-size` attribute, else the element it is in. A user unit is a millimetre here, and a
    /// letter is 0.7 of the font size high.
    #[test]
    fn a_text_takes_its_font_size_from_its_style_or_the_element_it_is_in() {
        for (body, size) in [
            (r#"<text x="1" y="5" style="font-size:3.175px;line-height:1.25">A</text>"#, 3.175),
            (r#"<text x="1" y="5" font-size="9" style="fill:#000; Font-Size : 2 ">A</text>"#, 2.0),
            (r#"<text x="1" y="5" style="font-size:2;font-size:3;font-size:nonsense">A</text>"#, 3.0),
            (r#"<text x="1" y="5" style="font-size:2 !important;font-size:3">A</text>"#, 2.0),
            (r#"<g font-size="4"><g><text x="1" y="5">A</text></g></g>"#, 4.0),
            (r#"<g style="font-size:4px"><text x="1" y="5" font-size="150%">A</text></g>"#, 6.0),
            (r#"<g font-size="4"><text x="1" y="5" style="font-size:0.5em">A</text></g>"#, 2.0),
            (r#"<g font-size="4"><text x="1" y="5" font-size="5">A</text></g>"#, 5.0),
            (r#"<g font-size="4"><line x1="0" y1="0" x2="0" y2="0"/></g><text x="1" y="5">A</text>"#, 16.0),
            (r#"<text x="1" y="5" font-size="3pt">A</text>"#, 4.0),
            (r#"<text x="1" y="5" style="font-size:2 !IMPORTANT;font-size:3">A</text>"#, 2.0),
            // A value that is no size is dropped.
            (r#"<text x="1" y="5" font-size="5" style="font-size:bogus2">A</text>"#, 5.0),
            (r#"<text x="1" y="5" font-size="5" style="font-size:2 3;font-size:4rem">A</text>"#, 5.0),
            // `inherit` and the named sizes are sizes too.
            (r#"<g font-size="4"><text x="1" y="5" font-size="9" style="font-size:2;font-size:inherit">A</text></g>"#, 4.0),
            (r#"<g font-size="4"><text x="1" y="5" font-size="medium">A</text></g>"#, 16.0),
            (r#"<g font-size="4"><text x="1" y="5" style="font-size:xx-large">A</text></g>"#, 32.0),
            // What a reference points at inherits from the reference, not from where it is written.
            (r##"<defs font-size="9"><text id="t" x="1" y="5">A</text></defs><g font-size="4"><use href="#t"/></g>"##, 4.0),
            (r##"<defs><g id="t"><text x="1" y="5" font-size="2em">A</text></g></defs><use href="#t" font-size="1"/>"##, 2.0),
            (r##"<symbol id="t"><text x="1" y="5">A</text></symbol><use href="#t" style="font-size:3px"/>"##, 3.0),
        ] {
            let g = read_svg(&format!(r#"<svg width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#)).unwrap();
            let heights: Vec<f64> = g.iter().filter_map(|g| if let Geom2::Text { height, .. } = g { Some(*height) } else { None }).collect();
            assert!(matches!(heights[..], [h] if (h - 0.7 * size).abs() < 1e-9), "{body}: {heights:?}");
        }
    }

    #[test]
    fn a_viewbox_is_fitted_to_its_box_as_preserve_aspect_ratio_says() {
        // A user unit of the outer drawing is a millimetre; y is flipped.
        let read = |body: &str| read_svg(&format!(r##"<svg width="200mm" height="100mm" viewBox="0 0 200 100">{body}</svg>"##)).unwrap();
        let near = |a: Vec2, x: f64, y: f64| a.dist(Vec2::new(x, y)) < 1e-9;
        // A 10 by 10 `viewBox` drawn in a box 40 wide and 20 high; the line runs from (0, 5) to (10, 10).
        let nested = |ratio: &str| {
            let g = read(&format!(
                r#"<svg width="40" height="20" viewBox="0 0 10 10" preserveAspectRatio="{ratio}"><line x1="0" y1="5" x2="10" y2="10"/></svg>"#
            ));
            match g.as_slice() {
                [Geom2::Line(a, b)] => (*a, *b),
                other => panic!("{ratio}: expected one line, got {other:?}"),
            }
        };
        // `none`: four to the unit along x, two along y.
        let (a, b) = nested("none");
        assert!(near(a, 0.0, -10.0) && near(b, 40.0, -20.0), "none: {a:?} {b:?}");
        // `meet`: two to the unit, at the left, the middle or the right.
        for (ratio, left) in [("xMinYMid meet", 0.0), ("xMidYMid", 10.0), ("xMaxYMin", 20.0), ("defer xMaxYMax meet", 20.0)] {
            let (a, b) = nested(ratio);
            assert!(near(a, left, -10.0) && near(b, left + 20.0, -20.0), "{ratio}: {a:?} {b:?}");
        }
        // `slice`: four to the unit, the 40 high drawing cut to the box at the top, middle or bottom.
        for (ratio, shift) in [("xMidYMin slice", 0.0), ("xMidYMid slice", -10.0), ("xMinYMax slice", -20.0)] {
            let (a, b) = nested(ratio);
            assert!(near(a, 0.0, -(20.0 + shift)) && near(b, 40.0, -(40.0 + shift)), "{ratio}: {a:?} {b:?}");
        }
        // A value that does not follow the grammar is the default, `xMidYMid meet`.
        for ratio in ["", "stretch", "xMidYMid fit", "xMidYMidx", "xmidymid", "none meet slice", "defer defer none"] {
            let (a, b) = nested(ratio);
            assert!(near(a, 10.0, -10.0) && near(b, 30.0, -20.0), "{ratio:?}: {a:?} {b:?}");
        }
        // Text in a stretched drawing takes the scale along its height: a font size of 1 is 2 high here.
        let g = read(r#"<svg width="40" height="20" viewBox="0 0 10 10" preserveAspectRatio="none"><text x="1" y="5" font-size="1">A</text></svg>"#);
        assert!(matches!(&g[..], [Geom2::Text { at, height, .. }] if near(*at, 4.0, -10.0) && (height - 1.4).abs() < 1e-9), "{g:?}");
        // A symbol says it too: drawn 20 by 10 with `none`, its 10 by 10 square is twice as wide.
        let g = read(
            r##"<defs><symbol id="s" viewBox="0 0 10 10" preserveAspectRatio="none"><path d="M0 0 L10 10"/></symbol></defs><use href="#s" width="20" height="10"/>"##,
        );
        assert!(matches!(g[..], [Geom2::Line(a, b)] if near(a, 0.0, 0.0) && near(b, 20.0, -10.0)), "{g:?}");
    }

    /// #15538: a reference that gives the element it points at a box of no size, or an element
    /// whose `viewBox` has no size, draws nothing: the shapes it holds are left out, not drawn at
    /// their own size.
    #[test]
    fn a_reference_in_a_box_of_no_size_draws_nothing() {
        let doc =
            |body: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"##);
        let symbol = r##"<defs><symbol id="s" viewBox="0 0 10 10"><path d="M0 0 L10 10"/></symbol></defs>"##;
        // A box of no width: nothing is drawn.
        let g = read_svg(&doc(&format!(r##"{symbol}<use href="#s" width="0" height="10"/>"##))).unwrap();
        assert!(g.is_empty(), "{g:?}");
        // A `viewBox` of no size: nothing is drawn.
        let empty = r##"<defs><symbol id="t" viewBox="0 0 0 10"><path d="M0 0 L10 10"/></symbol></defs>"##;
        let g = read_svg(&doc(&format!(r##"{empty}<use href="#t"/>"##))).unwrap();
        assert!(g.is_empty(), "{g:?}");
    }

    /// A transform that scales a shape past the range of `f64` is refused with a clear error
    /// instead of handing the sketch an infinite curve (solidcraft#5020).
    #[test]
    fn geometry_scaled_to_infinity_is_refused() {
        let doc = |body: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100mm" height="100mm">{body}</svg>"#);
        for body in [
            r#"<g transform="scale(1e308)"><circle r="5"/></g>"#,
            r#"<g transform="scale(1e308)"><g transform="scale(1e308)"></g></g>"#,
            r#"<g transform="scale(1e308)"><rect width="5" height="5"/></g>"#,
            r#"<g transform="scale(1e308)"><path d="M0 0 C 1 1 2 2 5 5"/></g>"#,
            r#"<g transform="matrix(1e308 0 0 1e308 1e308 1e308)"><line x1="1" y1="1" x2="5" y2="5"/></g>"#,
            r#"<g transform="scale(1e308)"><text x="0" y="0" font-size="16">A</text></g>"#,
        ] {
            match read_svg(&doc(body)) {
                Err(IoError::Invalid(m)) => assert!(m.contains("out of range"), "{body}: {m}"),
                other => panic!("{body}: expected an out-of-range error, got {other:?}"),
            }
        }
        // Large but finite drawings still read.
        let g = read_svg(&doc(r#"<g transform="scale(1e6)"><circle r="5"/></g>"#)).unwrap();
        assert!(matches!(g[0], Geom2::Circle(_, r) if (r - 5e6).abs() < 1e-3));
    }

    #[test]
    fn use_references_bound_cumulative_reparsed_bytes() {
        let pad = "a".repeat(32 << 20);
        let big = format!(r#"<g id="big"><!--{pad}--><path d="M0 0 L10 10"/></g>"#);
        let doc = |uses: usize| {
            let refs = r##"<use href="#big"/>"##.repeat(uses);
            format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><defs>{big}</defs>{refs}</svg>"##)
        };
        assert_eq!(read_svg(&doc(1)).unwrap().len(), 1);
        match read_svg(&doc(9)) {
            Err(IoError::Invalid(m)) => assert!(m.contains("too complex"), "{m}"),
            other => panic!("expected a complexity error, got {other:?}"),
        }

        // Exact boundary check on SvgReader::use_bytes without allocating 256 MiB.
        let tiny =
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm"><defs><path id="p" d="M0 0 L1 1"/></defs><use href="#p"/></svg>"##;
        let ids = index_ids(tiny).unwrap();
        let span_len = ids["p"].len();
        for (initial, ok) in [(MAX_USE_BYTES - span_len, true), (MAX_USE_BYTES - span_len + 1, false)] {
            let mut reader = SvgReader {
                text: tiny,
                px_mm: PX_MM,
                ids: ids.clone(),
                indexed: true,
                unheld: None,
                out: Out {
                    g: Vec::new(),
                    warnings: Vec::new(),
                    fill_warnings: Vec::new(),
                    fields: Vec::new(),
                    clockwise: Vec::new(),
                    keep_empty_fields: false,
                    unread_runs: 0,
                    left_out: SvgLeftOut::default(),
                },
                chain: Vec::new(),
                work: 0,
                use_bytes: initial,
            };
            let res = reader.read_span(0..tiny.len(), (Tf::ID, Paint::default()), 0, None);
            assert_eq!(res.is_ok(), ok, "initial={initial}, span_len={span_len}, res={res:?}");
        }
    }
}
