//! IGES 5.3 import, written from the published specification. The file's manifold solid B-reps
//! (186), shells (514) that no solid holds (open bodies, or solids when they close) and trimmed
//! or bounded surfaces (144, 143) and bare B-spline (128) and ruled (118) surfaces (sewn into
//! shells by their shared edges) are
//! restated as an equivalent STEP exchange and read by the STEP reader, so both formats share
//! one geometry and topology path.
//!
//! Files are untrusted: sizes, entity counts, references and recursion are bounded; anything
//! that cannot be read becomes a warning.

use cad_geom::det::DetMath;
use solidcore_ops::form_fill::rechart::{Tensor, restricted};
use solidcore_record::brep::{Curve, Frame};
use solidcraft_geom::bspline::{HPoint, segment};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

mod assembly;

/// Largest IGES file we read by default.
pub const MAX_IGES_BYTES: usize = 512 << 20;

/// The largest IGES text [`translate`] reads, in bytes; `solidcraft_io::limits` keeps it at the
/// limit in force (Preferences › General › Largest file to open, or `--max-file-size`), so
/// the reader reads every file the size check let through (#20304).
static MAX_BYTES: AtomicUsize = AtomicUsize::new(MAX_IGES_BYTES);

/// Read IGES texts of up to `bytes` from now on (never less than the default).
pub fn set_max_bytes(bytes: usize) {
    MAX_BYTES.store(bytes.max(MAX_IGES_BYTES), Ordering::Relaxed);
}

/// The largest IGES text [`translate`] reads now.
pub fn max_bytes() -> usize {
    MAX_BYTES.load(Ordering::Relaxed)
}
const MAX_ENTITIES: usize = 2_000_000;
const MAX_DEPTH: usize = 32;
const MAX_LIST: usize = 1_000_000;
/// Entities visited and segments produced while expanding model curves. A composite curve
/// (102) lists its children by pointer, and nothing stops a tree whose every node names the
/// same child twice: 30 levels under the depth cap is 2^30 leaf visits and about 160 GB of
/// segments. The depth cap alone does not see fan-out, and a node that produces no segment
/// trips no output bound, so the visits are counted too.
const MAX_CURVE_WORK: usize = 4 * MAX_ENTITIES;

type R<T> = Result<T, String>;
type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> Option<V3> {
    let n = norm(a);
    (n > 1e-300 && n.is_finite()).then(|| mul(a, 1.0 / n))
}

/// A rigid (or general affine) map: rows of a 3×4 matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Xf([[f64; 4]; 3]);

impl Xf {
    const ID: Xf = Xf([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]);
    fn point(&self, p: V3) -> V3 {
        let m = &self.0;
        [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
    }
    fn dir(&self, d: V3) -> V3 {
        let m = &self.0;
        [0, 1, 2].map(|i| m[i][0] * d[0] + m[i][1] * d[1] + m[i][2] * d[2])
    }
    /// `self` after `inner` (inner applied first).
    fn then(&self, inner: &Xf) -> Xf {
        let (a, b) = (&self.0, &inner.0);
        let mut m = [[0.0; 4]; 3];
        for i in 0..3 {
            for j in 0..4 {
                m[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>() + if j == 3 { a[i][3] } else { 0.0 };
            }
        }
        Xf(m)
    }
    fn det(&self) -> f64 {
        let m = &self.0;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }
    /// Scale of lengths (cube root of the determinant's size).
    fn scale(&self) -> f64 {
        self.det().abs().det_cbrt()
    }
    /// The normal of a curve's definition plane once placed: the image of its Z axis, turned
    /// over by a mirror (a matrix of negative determinant, form 1), so that the curve still runs
    /// counter-clockwise about it as it does about Z in its own plane.
    fn curve_normal(&self) -> Option<V3> {
        let z = unit(self.dir([0.0, 0.0, 1.0]))?;
        Some(if self.det() < 0.0 { mul(z, -1.0) } else { z })
    }
}

/// One directory entry.
#[derive(Clone, Debug, Default)]
struct De {
    typ: i64,
    pd: usize,
    xform: i64,
    color: i64,
    lines: usize,
    form: i64,
    label: String,
    /// Status number, digits 1 and 2: the entity is blanked, hidden in the system that wrote it.
    blank: bool,
    /// Status number, digits 7 and 8: 1 leaves an entity's status to each of its members.
    hierarchy: i64,
}

/// The parsed file: directory entries (by DE sequence number) and their parameter tokens.
struct Iges {
    des: HashMap<usize, De>,
    params: HashMap<usize, Vec<String>>,
    /// Millimetres per model unit.
    unit: f64,
    /// Minimum resolution (model units).
    resolution: f64,
    /// Global section field 5: the system that wrote the file.
    native_system: String,
    /// What the Global section got wrong or left unsaid (units, string lengths, model scale).
    warnings: Vec<String>,
}

/// Split parameter text into fields at `delim`, stopping at `rdelim`; Hollerith strings (`nH…`)
/// may contain either.
fn tokens(input: &[u8], delim: u8, rdelim: u8, decode: &dyn Fn(&[u8]) -> String) -> Vec<String> {
    tokens_from(input, delim, rdelim, decode, None)
}

/// The most Global-section fields read: IGES 5.3 defines 26, so the rest of a longer section is
/// ignored.
const GLOBAL_FIELDS_MAX: usize = 64;

/// [`tokens`]; with `warnings` (the Global section: its fields number from 3) a string that
/// claims more characters than it has is ended at the next delimiter, and says so. A claim is
/// believed (so a string may hold delimiters) when the count ends the string at a delimiter,
/// the end of the text, or only blanks before one; otherwise the count has swallowed the
/// fields that follow.
fn tokens_from(mut input: &[u8], delim: u8, rdelim: u8, decode: &dyn Fn(&[u8]) -> String, mut warnings: Option<&mut Vec<String>>) -> Vec<String> {
    let separator = |b: &u8| *b == delim || *b == rdelim;
    let mut out = Vec::new();
    while !input.is_empty() {
        // The Global section has 26 fields (IGES 5.3); stopping well past that keeps a hostile
        // section's scans, and its warnings, bounded.
        if warnings.is_some() && out.len() >= GLOBAL_FIELDS_MAX {
            break;
        }
        let end = input.iter().position(separator).unwrap_or(input.len());
        let field = &input[..end];
        // Only the length prefix is syntax. A name can contain separators and span cards.
        let counted = field.iter().position(|b| matches!(b, b'H' | b'h')).and_then(|h| {
            let digits = field[..h].trim_ascii();
            if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let n = std::str::from_utf8(digits).ok()?.parse::<usize>().ok()?;
            Some((h + 1, n))
        });
        let end = if let Some((start, n)) = counted {
            let take = start.saturating_add(n);
            let mut after = take.min(input.len());
            if let Some(w) = warnings.as_deref_mut() {
                let actual = input[start..].iter().position(separator).unwrap_or(input.len() - start);
                let ends_cleanly = take <= input.len() && input[take..].iter().take_while(|b| !separator(b)).all(u8::is_ascii_whitespace);
                if n > actual && !ends_cleanly {
                    after = start + actual;
                    w.push(format!(
                        "IGES Global field {}: the string declares {n} characters but has {actual}; it ends at the next delimiter",
                        out.len() + 3
                    ));
                }
            }
            out.push(decode(&input[start..after]));
            after + input[after..].iter().position(separator).unwrap_or(input.len() - after)
        } else {
            if end < input.len() || !field.trim_ascii().is_empty() {
                out.push(decode(field.trim_ascii()));
            }
            end
        };
        if input.get(end) != Some(&delim) {
            break;
        }
        input = &input[end + 1..];
    }
    out
}

fn num(s: &str) -> Option<f64> {
    let t = s.trim().replace(['D', 'd'], "E");
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn int(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return Some(0);
    }
    t.parse::<i64>().ok().or_else(|| num(t).filter(|x| x.fract() == 0.0 && x.abs() < 1e15).map(|x| x as i64))
}

/// The global section's parameter and record delimiters (`,` and `;` unless it names others) and
/// its fields from field 3 on (field k, 1-based, is `[k - 3]`), from its text (columns 1–72 of
/// its lines run on).
fn global_fields(mut g: &[u8], decode: &dyn Fn(&[u8]) -> String, warnings: &mut Vec<String>) -> (u8, u8, Vec<String>) {
    fn delimiter(input: &mut &[u8], default: u8) -> u8 {
        if let [b'1', b'H' | b'h', value, rest @ ..] = *input {
            *input = rest;
            *value
        } else {
            default
        }
    }
    let delim = delimiter(&mut g, b',');
    g = g.strip_prefix(&[delim]).unwrap_or(g);
    let rdelim = delimiter(&mut g, b';');
    g = g.strip_prefix(&[delim]).unwrap_or(g);
    (delim, rdelim, tokens_from(g, delim, rdelim, decode, Some(warnings)))
}

/// The global section's native system ID (field 5) as the restated STEP header names it: ASCII
/// without control characters, a backslash (a STEP string's escape) as a space.
fn header_system(native: &str) -> String {
    native.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).map(|c| if c == '\\' { ' ' } else { c }).collect()
}

/// The program that wrote an IGES file (`text`): its global section's native system ID (field 5)
/// as an import of the file names it. [`iges_to_step`] writes it as the STEP header's originating
/// system, where the STEP import reads it: ASCII without control characters, a backslash as a
/// space, trimmed. Only the global section's lines (`G` in column 73, up to the terminate line)
/// are read, so the text may be those lines alone. Empty when the file does not say.
pub fn iges_native_system(text: &str) -> String {
    iges_native_system_bytes(text.as_bytes(), &utf8_field)
}

fn utf8_field(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Read the producer from raw cards, decoding text only after the byte-counted fields are split.
pub fn iges_native_system_bytes(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> String {
    let mut g = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        match line.get(72) {
            Some(b'G') => g.extend_from_slice(&line[..72]),
            Some(b'T') => break,
            _ => {}
        }
    }
    let (_, _, gf) = global_fields(&g, decode, &mut Vec::new());
    header_system(gf.get(2).map_or("", |s| s.trim())).trim().to_string()
}

fn parse(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> R<Iges> {
    let mut g = Vec::new();
    let mut d_lines = Vec::new();
    let mut p_lines = HashMap::new();
    for line in bytes.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match line.get(72) {
            Some(b'G') => g.extend_from_slice(&line[..72]),
            Some(b'D') => d_lines.push(&line[..72]),
            Some(b'P') => {
                let seq = std::str::from_utf8(&line[73..80.min(line.len())]).ok().and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0);
                p_lines.insert(seq, &line[..64]);
            }
            Some(b'T') => break,
            Some(b'C') => return Err("compressed IGES is not supported".into()),
            Some(b'B') => return Err("binary IGES is not supported".into()),
            _ => {}
        }
        if d_lines.len() > 2 * MAX_ENTITIES {
            return Err("too many entities".into());
        }
    }
    let mut warnings = Vec::new();
    let (delim, rdelim, gf) = global_fields(&g, decode, &mut warnings);
    // Field k (1-based) is gf[k - 3].
    let field = |k: usize| gf.get(k.wrapping_sub(3)).map(String::as_str).unwrap_or("");
    let unit = units(field(14), field(15), &mut warnings);
    if let Some(scale) = num(field(13)).filter(|s| *s > 0.0 && (s - 1.0).abs() > 1e-9) {
        warnings.push(format!("IGES Global field 13: the model scale is {scale}, which is not applied"));
    }
    let resolution = num(field(19)).filter(|x| *x > 0.0).unwrap_or(1e-6);
    // Directory: two lines per entity, nine 8-column fields each.
    let mut des = HashMap::new();
    for (k, pair) in d_lines.chunks(2).enumerate() {
        let [a, b] = pair else { break };
        let number = |card: &[u8], i: usize| std::str::from_utf8(&card[i * 8..i * 8 + 8]).ok().and_then(int).unwrap_or(0);
        // The status number: four numbers of two digits (columns 65 to 72 of the first line).
        let status = |i: usize| std::str::from_utf8(&a[64 + 2 * i..66 + 2 * i]).ok().and_then(int).unwrap_or(0);
        let de = De {
            typ: number(a, 0),
            pd: number(a, 1).max(0) as usize,
            xform: number(a, 6),
            color: number(b, 2),
            lines: number(b, 3).clamp(0, 1_000_000) as usize,
            form: number(b, 4),
            label: decode(b[56..64].trim_ascii()),
            blank: status(0) == 1,
            hierarchy: status(3),
        };
        des.insert(2 * k + 1, de);
    }
    let mut params = HashMap::new();
    // Nothing stops thousands of directory entries from naming the same parameter range, and
    // each one materialises that range as its own string and token list. Keep the total text
    // proportional to the parameter section the file actually carries.
    let max_lines = p_lines.len().saturating_mul(4).saturating_add(1024);
    let mut lines_used = 0usize;
    for (seq, de) in &des {
        lines_used = lines_used.saturating_add(de.lines.max(1));
        if lines_used > max_lines {
            return Err("the file's parameter data is too large".into());
        }
        let mut s = Vec::new();
        for l in de.pd..de.pd.saturating_add(de.lines.max(1)) {
            // Columns 1–64 run on (a long string may continue on the next line).
            match p_lines.get(&l) {
                Some(x) => s.extend_from_slice(x),
                None => break,
            }
        }
        let t = tokens(&s, delim, rdelim, decode);
        params.insert(*seq, t);
    }
    if des.is_empty() {
        return Err("the file has no entities".into());
    }
    Ok(Iges { des, params, unit, resolution, native_system: field(5).trim().to_string(), warnings })
}

/// Millimetres per unit for a unit flag (Global field 14) in IGES 5.3 table.
fn flag_unit(flag: i64) -> Option<f64> {
    Some(match flag {
        1 => 25.4,
        2 => 1.0,
        4 => 304.8,
        5 => 1_609_344.0,
        6 => 1000.0,
        7 => 1e6,
        8 => 0.0254,
        9 => 1e-3,
        10 => 10.0,
        11 => 2.54e-5,
        _ => return None,
    })
}

/// Millimetres per unit for a unit label (Global field 15), upper case.
fn label_unit(label: &str) -> Option<f64> {
    Some(match label {
        "IN" | "INCH" | "INCHES" => 25.4,
        "FT" | "FEET" => 304.8,
        "MI" => 1_609_344.0,
        "M" | "METER" | "METRE" => 1000.0,
        "KM" => 1e6,
        "MIL" => 0.0254,
        "UM" => 1e-3,
        "CM" => 10.0,
        "UIN" => 2.54e-5,
        "MM" => 1.0,
        _ => return None,
    })
}

/// Millimetres per model unit from the unit flag (field 14) and label (field 15). The flag wins
/// when it is valid, even against a label that says otherwise (and a mismatch is a warning); a
/// blank or invalid flag falls back to a known label, and then to millimetres. Said in
/// `warnings` whenever the file is not clear and whenever the unit is not the millimetre.
fn units(flag_text: &str, label_text: &str, warnings: &mut Vec<String>) -> f64 {
    let label = label_text.trim().to_ascii_uppercase();
    let from_label = label_unit(&label);
    let flag = int(flag_text).filter(|_| !flag_text.trim().is_empty());
    let shown = format!("flag {}, label \"{}\"", flag_text.trim(), label_text.trim());
    let unit = match flag {
        Some(3) => match from_label {
            Some(u) => u,
            None => {
                warnings.push(format!("IGES Global fields 14 and 15: unit flag 3 needs a known label ({shown}); reading millimetres"));
                1.0
            }
        },
        Some(f) if flag_unit(f).is_some() => {
            let u = flag_unit(f).unwrap_or(1.0);
            if from_label.is_some_and(|l| (l - u).abs() > u * 1e-9) {
                warnings.push(format!("IGES Global fields 14 and 15 disagree ({shown}); using the flag"));
            }
            u
        }
        _ => match from_label {
            Some(u) => {
                warnings.push(format!("IGES Global field 14: the unit flag is blank or invalid; using the label ({shown})"));
                u
            }
            None => {
                warnings.push(format!("IGES Global fields 14 and 15: no usable unit ({shown}); reading millimetres"));
                1.0
            }
        },
    };
    if (unit - 1.0).abs() > 1e-9 {
        warnings.push(format!("IGES units: {shown}, {unit} mm per unit"));
    }
    unit
}

/// Points a segment keeps along its curve, ends included: the curve's parameter run split in
/// `SAMPLES - 1` equal steps. Two faces may write the one curve with different parameters (a
/// conic as a rational spline in one, an arc in the other), so the points of two copies are not
/// the same points, but each copy's points lie on the other curve ([`same_curve`]).
const SAMPLES: usize = 17;

/// A model curve segment ready for an edge: STEP curve id, its end points, points a quarter and
/// three quarters of the way along and one at the middle, `SAMPLES` points all along it (for
/// matching shared edges), and whether the curve runs from `b` to `a`; and its geometry, for a
/// curve that has to be made to end where its piece meets the next ([`Tr::closed`]).
#[derive(Clone, Copy, Debug)]
struct Seg {
    curve: u64,
    a: V3,
    b: V3,
    q: V3,
    q3: V3,
    mid: V3,
    pts: [V3; SAMPLES],
    rev: bool,
    shape: Shape,
}

/// A segment's curve as it can be rebuilt: a line, or the B-spline `Tr::splines[i]`; another
/// curve keeps its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Line,
    Spline(usize),
    Other,
}

impl Seg {
    fn along(curve: u64, f: impl Fn(f64) -> V3) -> Seg {
        let step = (SAMPLES - 1) as f64;
        let pts: [V3; SAMPLES] = std::array::from_fn(|k| f(k as f64 / step));
        Seg {
            curve,
            a: pts[0],
            b: pts[SAMPLES - 1],
            q: pts[SAMPLES / 4],
            q3: pts[3 * SAMPLES / 4],
            mid: pts[SAMPLES / 2],
            pts,
            rev: false,
            shape: Shape::Other,
        }
    }
    fn with(self, shape: Shape) -> Seg {
        Seg { shape, ..self }
    }
    /// Its length, along the points it keeps.
    fn length(&self) -> f64 {
        norm(sub(self.q, self.a)) + norm(sub(self.mid, self.q)) + norm(sub(self.q3, self.mid)) + norm(sub(self.b, self.q3))
    }
    fn reversed(self) -> Seg {
        let mut pts = self.pts;
        pts.reverse();
        Seg { a: self.b, b: self.a, q: self.q3, q3: self.q, pts, rev: !self.rev, ..self }
    }
}

/// The STEP exchange being written.
struct Out {
    lines: Vec<String>,
}

impl Out {
    fn add(&mut self, s: impl Into<String>) -> u64 {
        self.lines.push(s.into());
        self.lines.len() as u64
    }
    fn point(&mut self, p: V3) -> u64 {
        self.add(format!("CARTESIAN_POINT('',({},{},{}))", r(p[0]), r(p[1]), r(p[2])))
    }
    fn dir(&mut self, d: V3) -> u64 {
        self.add(format!("DIRECTION('',({},{},{}))", r(d[0]), r(d[1]), r(d[2])))
    }
    fn placement(&mut self, o: V3, z: V3, x: V3) -> u64 {
        let (a, b, c) = (self.point(o), self.dir(z), self.dir(x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{a},#{b},#{c})"))
    }
}

fn r(x: f64) -> String {
    let s = format!("{x:?}");
    if s.contains('.') || s.contains('e') || s.contains('E') { s.replace('e', "E") } else { format!("{s}.") }
}

/// Any direction square to `z`.
fn perp(z: V3) -> V3 {
    let a = if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    unit(sub(a, mul(z, dot(a, z)))).unwrap_or([1.0, 0.0, 0.0])
}

/// A rational B-spline curve evaluated by de Boor's algorithm.
#[derive(Clone)]
struct Nurbs {
    deg: usize,
    knots: Vec<f64>,
    pts: Vec<[f64; 4]>,
}

/// A B-spline surface's knot vector read from a file: refused unless finite and never decreasing,
/// as a curve's is, so a later evaluation cannot be asked to clamp to an inverted range (#30880).
fn ordered_knots(seq: i64, knots: &[f64]) -> R<()> {
    if knots.iter().all(|k| k.is_finite()) && knots.windows(2).all(|w| w[0] <= w[1]) {
        Ok(())
    } else {
        Err(format!("entity {seq}: knots out of order"))
    }
}

impl Nurbs {
    fn eval(&self, t: f64) -> Option<V3> {
        let h = self.eval_h(t)?;
        (h[3].abs() > 1e-300).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
    }
    /// The homogeneous point (x·w, y·w, z·w, w) at `t`.
    fn eval_h(&self, t: f64) -> Option<[f64; 4]> {
        let p = self.deg;
        let n = self.pts.len();
        if n == 0 || self.knots.len() != n + p + 1 {
            return None;
        }
        let (lo, hi) = (self.knots[p], self.knots[n]);
        // `f64::clamp` panics when lo > hi or either is NaN: knots from a file are hostile (#30880).
        if !(lo <= hi) {
            return None;
        }
        let t = t.clamp(lo, hi);
        let mut k = p;
        while k + 1 < n && self.knots[k + 1] <= t {
            k += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=p).map(|j| self.pts[(k + j).saturating_sub(p).min(n - 1)]).collect();
        for rr in 1..=p {
            for j in (rr..=p).rev() {
                let i = k + j - p;
                let (a0, a1) = (self.knots[i], self.knots[(i + p + 1 - rr).min(self.knots.len() - 1)]);
                let alpha = if a1 > a0 { (t - a0) / (a1 - a0) } else { 0.0 };
                let (x, y) = (d[j - 1], d[j]);
                d[j] = [0, 1, 2, 3].map(|c| (1.0 - alpha) * x[c] + alpha * y[c]);
            }
        }
        d.get(p).copied()
    }
    fn range(&self) -> (f64, f64) {
        (self.knots.get(self.deg).copied().unwrap_or(0.0), self.knots.get(self.pts.len()).copied().unwrap_or(0.0))
    }
}

/// How far a start or end value may lie from a knot, as a fraction of the spline's range, and
/// still be that knot: files write them rounded, some to seven digits.
const RANGE_ROUNDING: f64 = 1e-7;

/// What the start and end values of a B-spline name of it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Used {
    Whole,
    Part(f64, f64),
    /// No part of it: a value is missing or outside the range, or they do not increase.
    Unclear,
}

/// The part of a B-spline over `knots`, of the range `(lo, hi)`, that its start and end values
/// `given` name. A value a rounding away from a knot is that knot, so a cut leaves no sliver.
fn used_part(knots: &[f64], (lo, hi): (f64, f64), given: [Option<f64>; 2]) -> Used {
    let near = RANGE_ROUNDING * (hi - lo);
    let at = |t: f64| {
        let knots = knots.iter().copied().filter(|k| (lo..=hi).contains(k) && (k - t).abs() <= near);
        knots.min_by(|x, y| (x - t).abs().total_cmp(&(y - t).abs())).unwrap_or(t)
    };
    let [Some(a), Some(b)] = given.map(|t| t.map(at)) else { return Used::Unclear };
    if !(lo <= a && a < b && b <= hi) {
        Used::Unclear
    } else if a == lo && b == hi {
        Used::Whole
    } else {
        Used::Part(a, b)
    }
}

/// The piece of a B-spline from `a` to `b` of its range: solidcore's exact [`segment`], a clamped
/// B-spline with the same points at the same parameters.
fn piece(nb: &Nurbs, a: f64, b: f64) -> Option<Nurbs> {
    let pts: Vec<HPoint> = nb.pts.iter().map(|&[x, y, z, w]| HPoint { x, y, z, w }).collect();
    let (knots, pts) = segment(nb.deg, &nb.knots, &pts, a, b).ok()?;
    pts.iter().all(|h| h.w > 0.0).then(|| Nurbs { deg: nb.deg, knots, pts: pts.iter().map(|h| [h.x, h.y, h.z, h.w]).collect() })
}

/// A B-spline surface's control net: `pts[i][j]` and `weights[i][j]`, `i` along u.
struct Net {
    m1: usize,
    m2: usize,
    s_knots: Vec<f64>,
    t_knots: Vec<f64>,
    pts: Vec<Vec<V3>>,
    weights: Vec<Vec<f64>>,
}

impl Net {
    fn h(&self, i: usize, j: usize) -> Option<[f64; 4]> {
        let (p, w) = (self.pts.get(i)?.get(j)?, *self.weights.get(i)?.get(j)?);
        Some([p[0] * w, p[1] * w, p[2] * w, w])
    }
    /// The curve of the net at v index `j` (along u).
    fn row(&self, j: usize) -> Option<Nurbs> {
        Some(Nurbs { deg: self.m1, knots: self.s_knots.clone(), pts: (0..self.pts.len()).map(|i| self.h(i, j)).collect::<Option<_>>()? })
    }
    /// The curve of the net at u index `i` (along v).
    fn col(&self, i: usize) -> Option<Nurbs> {
        let n = self.pts.get(i)?.len();
        Some(Nurbs { deg: self.m2, knots: self.t_knots.clone(), pts: (0..n).map(|j| self.h(i, j)).collect::<Option<_>>()? })
    }
    fn u_range(&self) -> (f64, f64) {
        Nurbs { deg: self.m1, knots: self.s_knots.clone(), pts: vec![[0.0; 4]; self.pts.len()] }.range()
    }
    fn v_range(&self) -> (f64, f64) {
        Nurbs { deg: self.m2, knots: self.t_knots.clone(), pts: vec![[0.0; 4]; self.pts.first().map_or(0, Vec::len)] }.range()
    }
    /// The point at (u, v): each row of the net at u, then the column of those points at v
    /// (homogeneous, so the weights combine as the rational tensor product does).
    fn point(&self, u: f64, v: f64) -> Option<V3> {
        let n = self.pts.first()?.len();
        let column = (0..n).map(|j| self.row(j)?.eval_h(u)).collect::<Option<Vec<_>>>()?;
        Nurbs { deg: self.m2, knots: self.t_knots.clone(), pts: column }.eval(v)
    }
    /// The piece over `u` by `v` of its range: solidcore's exact [`restricted`], a clamped surface
    /// with the same points at the same parameters.
    fn piece(&self, u: (f64, f64), v: (f64, f64)) -> Option<Net> {
        let width = self.pts.first().map_or(0, Vec::len);
        let controls = (0..width).map(|j| Some(self.row(j)?.pts)).collect::<Option<Vec<_>>>()?.concat();
        let whole = Tensor { degree: [self.m1, self.m2], knots: [self.s_knots.clone(), self.t_knots.clone()], controls };
        let part = restricted(&whole, [[u.0, u.1], [v.0, v.1]]).ok()?;
        let count = part.knots[0].len().checked_sub(self.m1 + 1).filter(|n| *n > 0)?;
        let rows = |i: usize| part.controls.iter().skip(i).step_by(count);
        let pts = (0..count).map(|i| rows(i).map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect()).collect();
        let weights = (0..count).map(|i| rows(i).map(|h| h[3]).collect()).collect();
        let ([m1, m2], [s_knots, t_knots]) = (part.degree, part.knots);
        Some(Net { m1, m2, s_knots, t_knots, pts, weights })
    }
    /// A record's B-spline surface (solidcore's), when it is one with a consistent net.
    fn of_record(s: &solidcore_record::brep::Surface) -> Option<Net> {
        use solidcore_record::brep::Surface;
        let (u_knots, v_knots, pts, weights): (_, _, Vec<Vec<V3>>, Vec<Vec<f64>>) = match s {
            Surface::Spline { u_knots, v_knots, points } => (u_knots, v_knots, points.clone(), points.iter().map(|r| vec![1.0; r.len()]).collect()),
            Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
                if homogeneous.iter().flatten().any(|h| !(h[3] > 0.0)) {
                    return None;
                }
                (
                    u_knots,
                    v_knots,
                    homogeneous.iter().map(|r| r.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect()).collect(),
                    homogeneous.iter().map(|r| r.iter().map(|h| h[3]).collect()).collect(),
                )
            }
            _ => return None,
        };
        let nv = pts.first()?.len();
        if nv == 0 || pts.iter().any(|r| r.len() != nv) {
            return None;
        }
        let m1 = u_knots.len().checked_sub(pts.len() + 1).filter(|m| *m >= 1)?;
        let m2 = v_knots.len().checked_sub(nv + 1).filter(|m| *m >= 1)?;
        Some(Net { m1, m2, s_knots: u_knots.clone(), t_knots: v_knots.clone(), pts, weights })
    }
}

/// A circular arc in its definition plane (at height `c[2]`), counter-clockwise from `a0` to
/// `a1` (radians, `a1 > a0`).
struct Arc {
    c: V3,
    rad: f64,
    a0: f64,
    a1: f64,
}

impl Arc {
    /// The arc placed by `x`, as an exact rational quadratic B-spline (pieces of at most a
    /// quarter turn).
    fn nurbs(&self, x: &Xf) -> Nurbs {
        let sweep = self.a1 - self.a0;
        let pieces = (sweep / std::f64::consts::FRAC_PI_2).ceil().clamp(1.0, 8.0) as usize;
        let step = sweep / pieces as f64;
        let w = (step / 2.0).det_cos();
        let on = |t: f64, k: f64| x.point([self.c[0] + k * t.det_cos(), self.c[1] + k * t.det_sin(), self.c[2]]);
        let mut pts = Vec::with_capacity(2 * pieces + 1);
        let mut knots = vec![0.0; 3];
        for i in 0..pieces {
            let t = self.a0 + step * i as f64;
            let (p, m) = (on(t, self.rad), on(t + step / 2.0, self.rad / w));
            pts.push([p[0], p[1], p[2], 1.0]);
            pts.push([m[0] * w, m[1] * w, m[2] * w, w]);
            if i > 0 {
                knots.extend([i as f64 / pieces as f64; 2]);
            }
        }
        let p = on(self.a1, self.rad);
        pts.push([p[0], p[1], p[2], 1.0]);
        knots.extend([1.0; 3]);
        Nurbs { deg: 2, knots, pts }
    }
}

struct Tr<'a> {
    f: &'a Iges,
    o: Out,
    warnings: Vec<String>,
    /// Sewing tolerance (mm).
    tol: f64,
    surf_cache: HashMap<(usize, [u64; 12]), u64>,
    /// Entities visited and segments produced while expanding curves (see `MAX_CURVE_WORK`).
    curve_work: usize,
    /// Composite curves (102) on the path being expanded.
    composites: Vec<i64>,
    /// The B-splines of segments ([`Shape::Spline`]).
    splines: Vec<Nurbs>,
    curves: HashMap<u64, (Curve, [f64; 2])>,
    /// Read B-spline curves whole: while an edge of a B-rep is read, which its vertices bound.
    whole: bool,
    /// The B-splines (126, 128) that could not be cut to their start and end values.
    unclear: RefCell<BTreeSet<i64>>,
}

fn xf_key(x: &Xf) -> [u64; 12] {
    let mut k = [0u64; 12];
    for i in 0..3 {
        for j in 0..4 {
            k[i * 4 + j] = x.0[i][j].to_bits();
        }
    }
    k
}

impl<'a> Tr<'a> {
    fn warn(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.warnings.contains(&s) && self.warnings.len() < 200 {
            self.warnings.push(s);
        }
    }
    /// An entity as a warning names it: its directory entry, type and form.
    fn describe(&self, seq: usize) -> String {
        match self.f.des.get(&seq) {
            Some(d) => format!("DE {seq} (type {} form {})", d.typ, d.form),
            None => format!("DE {seq}"),
        }
    }

    fn de(&self, seq: i64) -> R<&'a De> {
        let f = self.f;
        usize::try_from(seq).ok().and_then(|s| f.des.get(&s)).ok_or_else(|| format!("missing entity {seq}"))
    }
    fn p(&self, seq: i64) -> R<&'a [String]> {
        let f = self.f;
        usize::try_from(seq).ok().and_then(|s| f.params.get(&s)).map(Vec::as_slice).ok_or_else(|| format!("missing parameters of entity {seq}"))
    }
    /// Field `i` of an entity (field 0 is the entity type).
    fn n(&self, seq: i64, i: usize) -> R<f64> {
        self.p(seq)?.get(i).and_then(|s| num(s)).ok_or_else(|| format!("entity {seq}: bad number in field {i}"))
    }
    fn i(&self, seq: i64, i: usize) -> R<i64> {
        self.p(seq)?.get(i).and_then(|s| int(s)).ok_or_else(|| format!("entity {seq}: bad integer in field {i}"))
    }
    /// The entity's own transformation (its chain), in millimetres.
    fn own_xf(&self, seq: i64, depth: usize) -> R<Xf> {
        self.own_xf_in(seq, depth, self.f.unit)
    }
    /// The entity's own transformation with translations in units of `unit` millimetres (1 for
    /// a curve in a surface's parameter space, which has no length unit).
    fn own_xf_in(&self, seq: i64, depth: usize, unit: f64) -> R<Xf> {
        let de = self.de(seq)?;
        if de.xform <= 0 || depth > MAX_DEPTH {
            return Ok(Xf::ID);
        }
        let t = de.xform;
        let tde = self.de(t)?;
        if tde.typ != 124 {
            return Ok(Xf::ID);
        }
        let mut m = [[0.0; 4]; 3];
        for (row, r) in m.iter_mut().enumerate() {
            for (col, x) in r.iter_mut().enumerate() {
                *x = self.n(t, 1 + row * 4 + col)?;
            }
            r[3] *= unit;
        }
        let parent = self.own_xf_in(t, depth + 1, unit)?;
        Ok(parent.then(&Xf(m)))
    }
    fn pt(&self, seq: i64, i: usize) -> R<V3> {
        self.pt_in(seq, i, self.f.unit)
    }
    fn pt_in(&self, seq: i64, i: usize, u: f64) -> R<V3> {
        Ok([self.n(seq, i)? * u, self.n(seq, i + 1)? * u, self.n(seq, i + 2)? * u])
    }
    /// A point entity (116) or direction (123), placed.
    fn point_entity(&self, seq: i64, xf: &Xf) -> R<V3> {
        let x = xf.then(&self.own_xf(seq, 0)?);
        Ok(x.point(self.pt(seq, 1)?))
    }
    fn dir_entity(&self, seq: i64, xf: &Xf) -> R<V3> {
        let x = xf.then(&self.own_xf(seq, 0)?);
        unit(x.dir([self.n(seq, 1)?, self.n(seq, 2)?, self.n(seq, 3)?])).ok_or_else(|| format!("entity {seq}: zero direction"))
    }

    /// Curve segments of a model-space curve entity (composite curves give several).
    fn curve(&mut self, seq: i64, xf: &Xf, depth: usize) -> R<Vec<Seg>> {
        if depth > MAX_DEPTH {
            return Err("curves nested too deeply".into());
        }
        self.curve_work = self.curve_work.saturating_add(1);
        if self.curve_work > MAX_CURVE_WORK {
            return Err("the file's curves are too complex".into());
        }
        let out = self.curve_parts(seq, xf, depth)?;
        self.curve_work = self.curve_work.saturating_add(out.len());
        if self.curve_work > MAX_CURVE_WORK {
            return Err("a curve has too many segments".into());
        }
        Ok(out)
    }

    fn curve_parts(&mut self, seq: i64, xf: &Xf, depth: usize) -> R<Vec<Seg>> {
        let de = self.de(seq)?;
        let x = xf.then(&self.own_xf(seq, 0)?);
        match de.typ {
            110 => {
                let (a, b) = (x.point(self.pt(seq, 1)?), x.point(self.pt(seq, 4)?));
                if !(norm(sub(b, a)) > 0.0) {
                    return Ok(Vec::new());
                }
                let (pa, d) = (self.o.point(a), unit(sub(b, a)).ok_or("zero-length line")?);
                let dd = self.o.dir(d);
                let v = self.o.add(format!("VECTOR('',#{dd},{})", r(norm(sub(b, a)))));
                let c = self.o.add(format!("LINE('',#{pa},#{v})"));
                self.curves.insert(c, (Curve::Line { start: a, end: b }, [0.0, 1.0]));
                Ok(vec![Seg::along(c, |t| add(a, mul(sub(b, a), t))).with(Shape::Line)])
            }
            100 => {
                let Arc { c, rad, a0, a1 } = self.arc(seq)?;
                let zt = c[2];
                let at = |t: f64| x.point([c[0] + rad * t.det_cos(), c[1] + rad * t.det_sin(), zt]);
                let z = x.curve_normal().ok_or("degenerate arc frame")?;
                let xa = unit(x.dir([1.0, 0.0, 0.0])).ok_or("degenerate arc frame")?;
                let ax = self.o.placement(x.point(c), z, xa);
                let cid = self.o.add(format!("CIRCLE('',#{ax},{})", r(rad * x.scale())));
                self.curves.insert(
                    cid,
                    (
                        Curve::Circle {
                            frame: Frame { origin: x.point(c), x_axis: xa, y_axis: unit(x.dir([0.0, 1.0, 0.0])).ok_or("degenerate arc frame")? },
                            radius: rad * x.scale(),
                        },
                        [a0, a1],
                    ),
                );
                Ok(vec![Seg::along(cid, |t| at(a0 + (a1 - a0) * t))])
            }
            102 => {
                // A composite curve that contains itself, directly or through another, would
                // expand until the depth cap; refusing it on the way down is clearer.
                if self.composites.contains(&seq) {
                    return Err(format!("entity {seq}: composite curve contains itself"));
                }
                let n = self.i(seq, 1)?.clamp(0, MAX_LIST as i64) as usize;
                let mut out = Vec::new();
                self.composites.push(seq);
                let r = (|| {
                    for k in 0..n {
                        let s = self.i(seq, 2 + k)?;
                        out.extend(self.curve(s, &x, depth + 1)?);
                    }
                    Ok(out)
                })();
                self.composites.pop();
                r
            }
            126 => {
                let nb = self.nurbs_curve(seq, &x)?;
                let (t0, t1) = nb.range();
                for k in 0..=4 {
                    nb.eval(t0 + (t1 - t0) * k as f64 / 4.0).ok_or_else(|| format!("entity {seq}: B-spline cannot be evaluated"))?;
                }
                let c = self.write_nurbs_curve(&nb);
                let seg = Seg::along(c, |t| nb.eval(t0 + (t1 - t0) * t).unwrap_or([0.0; 3]));
                self.splines.push(nb);
                Ok(vec![seg.with(Shape::Spline(self.splines.len() - 1))])
            }
            104 => {
                // Ellipse (form 1) in canonical position: A x² + C y² + F = 0.
                let u = self.f.unit;
                let (a, b, c, d, e, f) = (self.n(seq, 1)?, self.n(seq, 2)?, self.n(seq, 3)?, self.n(seq, 4)?, self.n(seq, 5)?, self.n(seq, 6)?);
                let zt = self.n(seq, 7)? * u;
                if de.form != 1 || b.abs() > 1e-12 || d.abs() > 1e-12 || e.abs() > 1e-12 || !(a * f < 0.0 && c * f < 0.0) {
                    return Err(format!("entity {seq}: only canonical ellipses are read"));
                }
                let (ra, rb) = ((-f / a).sqrt() * u, (-f / c).sqrt() * u);
                let s = [self.n(seq, 8)? * u, self.n(seq, 9)? * u];
                let en = [self.n(seq, 10)? * u, self.n(seq, 11)? * u];
                let t0 = (s[1] / rb).det_atan2(s[0] / ra);
                let mut t1 = (en[1] / rb).det_atan2(en[0] / ra);
                while t1 <= t0 + 1e-12 {
                    t1 += std::f64::consts::TAU;
                }
                let at = |t: f64| x.point([ra * t.det_cos(), rb * t.det_sin(), zt]);
                let z = x.curve_normal().ok_or("degenerate ellipse frame")?;
                let xa = unit(x.dir([1.0, 0.0, 0.0])).ok_or("degenerate ellipse frame")?;
                let ax = self.o.placement(x.point([0.0, 0.0, zt]), z, xa);
                let k = x.scale();
                let cid = if (ra - rb).abs() < 1e-12 * ra {
                    self.o.add(format!("CIRCLE('',#{ax},{})", r(ra * k)))
                } else {
                    self.o.add(format!("ELLIPSE('',#{ax},{},{})", r(ra * k), r(rb * k)))
                };
                self.curves.insert(
                    cid,
                    (
                        Curve::Ellipse {
                            frame: Frame {
                                origin: x.point([0.0, 0.0, zt]),
                                x_axis: xa,
                                y_axis: unit(x.dir([0.0, 1.0, 0.0])).ok_or("degenerate ellipse frame")?,
                            },
                            radii: [ra * k, rb * k],
                        },
                        [t0, t1],
                    ),
                );
                Ok(vec![Seg::along(cid, |t| at(t0 + (t1 - t0) * t))])
            }
            130 => Err(format!("entity {seq}: offset curves are not read")),
            t => Err(format!("curve type {t} is not read")),
        }
    }

    /// A circular arc (100) in its definition plane, in millimetres.
    fn arc(&self, seq: i64) -> R<Arc> {
        let u = self.f.unit;
        let zt = self.n(seq, 1)? * u;
        let c = [self.n(seq, 2)? * u, self.n(seq, 3)? * u, zt];
        let s = [self.n(seq, 4)? * u, self.n(seq, 5)? * u, zt];
        let e = [self.n(seq, 6)? * u, self.n(seq, 7)? * u, zt];
        let rad = norm(sub(s, c));
        if !(rad > 0.0) {
            return Err(format!("entity {seq}: arc of zero radius"));
        }
        let a0 = (s[1] - c[1]).det_atan2(s[0] - c[0]);
        let mut a1 = (e[1] - c[1]).det_atan2(e[0] - c[0]);
        while a1 <= a0 + 1e-12 {
            a1 += std::f64::consts::TAU;
        }
        Ok(Arc { c, rad, a0, a1 })
    }

    /// A surface of revolution (120) whose generatrix is the circular arc `seq`, about the axis
    /// through `o` along `d`. A STEP surface of revolution turns the whole of its curve, and the
    /// whole circle turns into a whole sphere or torus (a sphere twice over when the arc is
    /// centred on the axis): the face's trim cannot pick its piece out of that, and the face
    /// meshed as the full ball. An arc in a plane through the axis is a sphere or a torus; any
    /// other arc turns as an exact rational B-spline of just the arc.
    fn revolved_arc(&mut self, seq: i64, xf: &Xf, o: V3, d: V3) -> R<u64> {
        let x = xf.then(&self.own_xf(seq, 0)?);
        let arc = self.arc(seq)?;
        let n = unit(x.dir([0.0, 0.0, 1.0])).ok_or("degenerate arc frame")?;
        let (centre, rad) = (x.point(arc.c), arc.rad * x.scale());
        let off = sub(centre, o);
        let h = dot(off, d);
        let rho = norm(sub(off, mul(d, h)));
        let tol = self.tol.max(rad * 1e-9);
        if dot(n, d).abs() < 1e-7 && dot(off, n).abs() <= tol {
            let ax = self.o.placement(add(o, mul(d, h)), d, perp(d));
            if rho <= tol {
                return Ok(self.o.add(format!("SPHERICAL_SURFACE('',#{ax},{})", r(rad))));
            }
            if rad < rho {
                return Ok(self.o.add(format!("TOROIDAL_SURFACE('',#{ax},{},{})", r(rho), r(rad))));
            }
        }
        let nb = arc.nurbs(&x);
        let curve = self.write_nurbs_curve(&nb);
        let (pa, dd) = (self.o.point(o), self.o.dir(d));
        let a1 = self.o.add(format!("AXIS1_PLACEMENT('',#{pa},#{dd})"));
        Ok(self.o.add(format!("SURFACE_OF_REVOLUTION('',#{curve},#{a1})")))
    }

    fn nurbs_curve(&self, seq: i64, x: &Xf) -> R<Nurbs> {
        self.nurbs_curve_in(seq, x, self.f.unit)
    }
    /// A B-spline curve (126), as the part of it between its start and end values.
    fn nurbs_curve_in(&self, seq: i64, x: &Xf, unit: f64) -> R<Nurbs> {
        /// Knot spans shorter than this are moved onto (0, 1).
        const MIN_KNOT_SPAN: f64 = 1e-4;
        let k = self.i(seq, 1)?;
        let m = self.i(seq, 2)?;
        if !(0..=MAX_LIST as i64).contains(&k) || !(1..=32).contains(&m) || m > k.max(1) + 1 {
            return Err(format!("entity {seq}: bad B-spline size"));
        }
        let (k, m) = (k as usize, m as usize);
        let nk = k + m + 2;
        let mut knots = Vec::with_capacity(nk);
        for j in 0..nk {
            knots.push(self.n(seq, 7 + j)?);
        }
        let base_w = 7 + nk;
        let base_p = base_w + k + 1;
        let mut pts = Vec::with_capacity(k + 1);
        for j in 0..=k {
            let w = self.n(seq, base_w + j)?;
            if !(w > 0.0) {
                return Err(format!("entity {seq}: non-positive weight"));
            }
            let p = x.point(self.pt_in(seq, base_p + 3 * j, unit)?);
            pts.push([p[0] * w, p[1] * w, p[2] * w, w]);
        }
        if knots.windows(2).any(|w| w[1] < w[0]) {
            return Err(format!("entity {seq}: knots out of order"));
        }
        let mut nb = Nurbs { deg: m, knots, pts };
        let (a, b) = nb.range();
        if !(b > a) {
            return Err(format!("entity {seq}: empty parameter range"));
        }
        if !self.whole {
            let end = base_p + 3 * (k + 1);
            let part = match used_part(&nb.knots, (a, b), [end, end + 1].map(|i| self.n(seq, i).ok())) {
                Used::Whole => None,
                Used::Part(a, b) => piece(&nb, a, b).or_else(|| self.note_unclear(seq)),
                Used::Unclear => self.note_unclear(seq),
            };
            nb = part.unwrap_or(nb);
        }
        let (a, b) = nb.range();
        // Some exporters write a curve over a knot span of 1e-7 or less. The STEP side reads a
        // span that small as a single value and refused the curve, losing the faces it bounds.
        // Moving and scaling the knots onto (0, 1) leaves the curve's shape as it is; nothing
        // else refers to its parameters.
        if b - a < MIN_KNOT_SPAN {
            let scale = 1.0 / (b - a);
            for k in &mut nb.knots {
                *k = (*k - a) * scale;
            }
        }
        Ok(nb)
    }

    /// Remember that B-spline `seq` is read whole for want of a usable part of it.
    fn note_unclear<T>(&self, seq: i64) -> Option<T> {
        self.unclear.borrow_mut().insert(seq);
        None
    }

    fn knot_text(knots: &[f64]) -> (String, String) {
        let mut ks: Vec<f64> = Vec::new();
        let mut ms: Vec<usize> = Vec::new();
        for &k in knots {
            match ks.last() {
                Some(&l) if (k - l).abs() <= 1e-14 * (1.0 + k.abs()) => {
                    if let Some(m) = ms.last_mut() {
                        *m += 1;
                    }
                }
                _ => {
                    ks.push(k);
                    ms.push(1);
                }
            }
        }
        (ms.iter().map(|m| m.to_string()).collect::<Vec<_>>().join(","), ks.iter().map(|k| r(*k)).collect::<Vec<_>>().join(","))
    }

    fn write_nurbs_curve(&mut self, nb: &Nurbs) -> u64 {
        let ids: Vec<String> = nb.pts.iter().map(|h| format!("#{}", self.o.point([h[0] / h[3], h[1] / h[3], h[2] / h[3]]))).collect();
        let (ms, ks) = Self::knot_text(&nb.knots);
        let rational = nb.pts.iter().any(|h| (h[3] - 1.0).abs() > 1e-12);
        let c = if rational {
            let ws: Vec<String> = nb.pts.iter().map(|h| r(h[3])).collect();
            self.o.add(format!(
                "(BOUNDED_CURVE()B_SPLINE_CURVE({},({}),.UNSPECIFIED.,.U.,.U.)B_SPLINE_CURVE_WITH_KNOTS(({ms}),({ks}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
                nb.deg,
                ids.join(","),
                ws.join(",")
            ))
        } else {
            self.o.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',{},({}),.UNSPECIFIED.,.U.,.U.,({ms}),({ks}),.UNSPECIFIED.)", nb.deg, ids.join(",")))
        };
        let (lo, hi) = nb.range();
        self.curves.insert(c, (Curve::RationalSpline { knots: nb.knots.clone(), homogeneous: nb.pts.clone() }, [lo, hi]));
        c
    }

    /// A surface entity as a STEP surface id.
    fn surface(&mut self, seq: i64, xf: &Xf) -> R<u64> {
        let key = (usize::try_from(seq).unwrap_or(0), xf_key(xf));
        if let Some(id) = self.surf_cache.get(&key) {
            return Ok(*id);
        }
        let id = self.surface_new(seq, xf)?;
        self.surf_cache.insert(key, id);
        Ok(id)
    }

    fn surface_new(&mut self, seq: i64, xf: &Xf) -> R<u64> {
        let de = self.de(seq)?;
        let x = xf.then(&self.own_xf(seq, 0)?);
        let u = self.f.unit;
        let k = x.scale();
        match de.typ {
            128 | 118 => {
                let net = self.net(seq, xf)?;
                Ok(self.write_net(&net))
            }
            108 => {
                let n = [self.n(seq, 1)?, self.n(seq, 2)?, self.n(seq, 3)?];
                let d = self.n(seq, 4)? * u;
                let nn = unit(n).ok_or_else(|| format!("entity {seq}: plane without a normal"))?;
                let o = mul(nn, d / norm(n));
                let (o, z) = (x.point(o), unit(x.dir(nn)).ok_or("degenerate plane")?);
                let ax = self.o.placement(o, z, perp(z));
                Ok(self.o.add(format!("PLANE('',#{ax})")))
            }
            190 => {
                let o = self.point_entity(self.i(seq, 1)?, &x)?;
                let z = self.dir_entity(self.i(seq, 2)?, &x)?;
                let xd = match self.i(seq, 3) {
                    Ok(p) if p > 0 && de.form == 1 => self.dir_entity(p, &x).unwrap_or_else(|_| perp(z)),
                    _ => perp(z),
                };
                let ax = self.o.placement(o, z, xd);
                Ok(self.o.add(format!("PLANE('',#{ax})")))
            }
            192 | 194 => {
                let o = self.point_entity(self.i(seq, 1)?, &x)?;
                let z = self.dir_entity(self.i(seq, 2)?, &x)?;
                let rad = self.n(seq, 3)? * u * k;
                let (angle, ref_field) = if de.typ == 194 { (self.n(seq, 4)?.to_radians(), 5) } else { (0.0, 4) };
                let xd = match self.i(seq, ref_field) {
                    Ok(p) if p > 0 && de.form == 1 => self.dir_entity(p, &x).unwrap_or_else(|_| perp(z)),
                    _ => perp(z),
                };
                let ax = self.o.placement(o, z, xd);
                Ok(if de.typ == 192 {
                    self.o.add(format!("CYLINDRICAL_SURFACE('',#{ax},{})", r(rad)))
                } else {
                    self.o.add(format!("CONICAL_SURFACE('',#{ax},{},{})", r(rad), r(angle)))
                })
            }
            196 => {
                let o = self.point_entity(self.i(seq, 1)?, &x)?;
                let rad = self.n(seq, 2)? * u * k;
                let (z, xd) = match (self.i(seq, 3), self.i(seq, 4)) {
                    (Ok(a), Ok(b)) if a > 0 && b > 0 && de.form == 1 => (self.dir_entity(a, &x)?, self.dir_entity(b, &x)?),
                    _ => (
                        unit(x.dir([0.0, 0.0, 1.0])).ok_or("degenerate sphere frame")?,
                        unit(x.dir([1.0, 0.0, 0.0])).ok_or("degenerate sphere frame")?,
                    ),
                };
                let ax = self.o.placement(o, z, xd);
                Ok(self.o.add(format!("SPHERICAL_SURFACE('',#{ax},{})", r(rad))))
            }
            198 => {
                let o = self.point_entity(self.i(seq, 1)?, &x)?;
                let z = self.dir_entity(self.i(seq, 2)?, &x)?;
                let (big, small) = (self.n(seq, 3)? * u * k, self.n(seq, 4)? * u * k);
                let xd = match self.i(seq, 5) {
                    Ok(p) if p > 0 && de.form == 1 => self.dir_entity(p, &x).unwrap_or_else(|_| perp(z)),
                    _ => perp(z),
                };
                let ax = self.o.placement(o, z, xd);
                Ok(self.o.add(format!("TOROIDAL_SURFACE('',#{ax},{},{})", r(big), r(small))))
            }
            120 => {
                // Axis line, generatrix, start and end angles (the face's trim bounds the turn).
                let axis = self.i(seq, 1)?;
                let generatrix = self.i(seq, 2)?;
                if self.de(axis)?.typ != 110 {
                    return Err(format!("entity {seq}: revolution axis is not a line"));
                }
                let ax_x = x.then(&self.own_xf(axis, 0)?);
                let (a, b) = (ax_x.point(self.pt(axis, 1)?), ax_x.point(self.pt(axis, 4)?));
                let d = unit(sub(b, a)).ok_or("zero-length revolution axis")?;
                if self.de(generatrix)?.typ == 100 {
                    return self.revolved_arc(generatrix, &x, a, d);
                }
                let segs = self.curve(generatrix, &x, 1)?;
                let [seg] = segs.as_slice() else { return Err(format!("entity {seq}: composite generatrix is not read")) };
                let (pa, dd) = (self.o.point(a), self.o.dir(d));
                let a1 = self.o.add(format!("AXIS1_PLACEMENT('',#{pa},#{dd})"));
                Ok(self.o.add(format!("SURFACE_OF_REVOLUTION('',#{},#{a1})", seg.curve)))
            }
            122 => {
                let segs = self.curve(self.i(seq, 1)?, &x, 1)?;
                let [seg] = segs.as_slice() else { return Err(format!("entity {seq}: composite directrix is not read")) };
                let end = x.point(self.pt(seq, 2)?);
                let v = sub(end, seg.a);
                let d = unit(v).ok_or("zero-length extrusion")?;
                let dd = self.o.dir(d);
                let vec = self.o.add(format!("VECTOR('',#{dd},{})", r(norm(v))));
                Ok(self.o.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{},#{vec})", seg.curve)))
            }
            140 => Err(format!("entity {seq}: offset surfaces are not read")),
            t => Err(format!("surface type {t} is not read")),
        }
    }

    /// The start point of a curve in a surface's parameter space (the B curve of a curve on a
    /// surface, 142): its (u, v) are the first two coordinates. Lines, arcs, B-splines and
    /// composites of them, as the specification lists for parameter-space curves.
    fn param_start(&self, seq: i64, depth: usize) -> R<V3> {
        if depth > MAX_DEPTH {
            return Err("parameter-space curves nested too deeply".into());
        }
        let de = self.de(seq)?;
        let x = self.own_xf_in(seq, 0, 1.0)?;
        let p = match de.typ {
            110 => self.pt_in(seq, 1, 1.0)?,
            100 => [self.n(seq, 4)?, self.n(seq, 5)?, self.n(seq, 1)?],
            126 => {
                let nb = self.nurbs_curve_in(seq, &Xf::ID, 1.0)?;
                nb.eval(nb.range().0).ok_or_else(|| format!("entity {seq}: B-spline cannot be evaluated"))?
            }
            102 if self.i(seq, 1)? > 0 => self.param_start(self.i(seq, 2)?, depth + 1)?,
            t => return Err(format!("parameter-space curve type {t} is not read")),
        };
        Ok(x.point(p))
    }

    /// The point of a B-spline (128) or ruled (118) surface at parameters (u, v) of the file,
    /// placed as `surface` places it. A ruled surface's (u, v) run from 0 to 1: u along its two
    /// curves, v across from the first to the second, and its point is `(1 - v) C1(u) + v C2(u)`
    /// (IGES §4.17). The net's edges v = v0 and v = v1 are the two curves themselves, but between
    /// rational curves of unequal weights its v is not the file's v, so the point is taken on the
    /// two edges and joined as the file joins them.
    fn surface_point(&self, seq: i64, xf: &Xf, u: f64, v: f64) -> R<V3> {
        let net = self.net(seq, xf)?;
        let none = || "surface cannot be evaluated".to_string();
        if self.de(seq)?.typ == 118 {
            let ((u0, u1), (v0, v1)) = (net.u_range(), net.v_range());
            let u = u0 + (u1 - u0) * u;
            let (a, b) = (net.point(u, v0).ok_or_else(none)?, net.point(u, v1).ok_or_else(none)?);
            return Ok(add(mul(a, 1.0 - v), mul(b, v)));
        }
        net.point(u, v).ok_or_else(none)
    }

    /// The control net of a B-spline (128) or ruled (118) surface entity, placed by `xf` and
    /// the entity's own transform.
    fn net(&self, seq: i64, xf: &Xf) -> R<Net> {
        let de = self.de(seq)?;
        let x = xf.then(&self.own_xf(seq, 0)?);
        match de.typ {
            128 => self.net_128(seq, &x),
            118 => self.ruled_net(seq, de.form, &x),
            t => Err(format!("entity {seq}: surface type {t} has no control net")),
        }
    }

    fn net_128(&self, seq: i64, x: &Xf) -> R<Net> {
        let (k1, k2, m1, m2) = (self.i(seq, 1)?, self.i(seq, 2)?, self.i(seq, 3)?, self.i(seq, 4)?);
        if !(0..=4096).contains(&k1) || !(0..=4096).contains(&k2) || !(1..=32).contains(&m1) || !(1..=32).contains(&m2) {
            return Err(format!("entity {seq}: bad B-spline surface size"));
        }
        let (k1, k2, m1, m2) = (k1 as usize, k2 as usize, m1 as usize, m2 as usize);
        if (k1 + 1) * (k2 + 1) > MAX_LIST {
            return Err(format!("entity {seq}: B-spline surface too large"));
        }
        let (n1, n2) = (k1 + m1 + 2, k2 + m2 + 2);
        let s_knots: Vec<f64> = (0..n1).map(|j| self.n(seq, 10 + j)).collect::<R<_>>()?;
        let t_knots: Vec<f64> = (0..n2).map(|j| self.n(seq, 10 + n1 + j)).collect::<R<_>>()?;
        ordered_knots(seq, &s_knots)?;
        ordered_knots(seq, &t_knots)?;
        let base_w = 10 + n1 + n2;
        let base_p = base_w + (k1 + 1) * (k2 + 1);
        // IGES runs the first index fastest: entry (i, j) is at j * (k1 + 1) + i.
        let mut pts = Vec::with_capacity(k1 + 1);
        let mut weights = Vec::with_capacity(k1 + 1);
        for i in 0..=k1 {
            let mut row = Vec::with_capacity(k2 + 1);
            let mut wrow = Vec::with_capacity(k2 + 1);
            for j in 0..=k2 {
                let idx = j * (k1 + 1) + i;
                let w = self.n(seq, base_w + idx)?;
                if !(w > 0.0) {
                    return Err(format!("entity {seq}: non-positive weight"));
                }
                row.push(x.point(self.pt(seq, base_p + 3 * idx)?));
                wrow.push(w);
            }
            pts.push(row);
            weights.push(wrow);
        }
        Ok(Net { m1, m2, s_knots, t_knots, pts, weights })
    }

    /// A ruled surface (118) between its two curves, made by solidcore
    /// (`solidcore_ops::surface::ruled`): `(1 - v) C1(u) + v C2(u)`, u the same fraction of each
    /// curve's range (form 1, equal parametric values). DIRFLG 1 joins the first curve's start to
    /// the second's end. Form 0 (equal relative arc length) is the same surface when both curves
    /// are lines, whose speed is constant; for other curves it is in general no B-spline, and it
    /// is refused rather than approximated.
    fn ruled_net(&self, seq: i64, form: i64, x: &Xf) -> R<Net> {
        let (c1, c2, dirflg) = (self.i(seq, 1)?, self.i(seq, 2)?, self.i(seq, 3)?);
        let lines = self.de(c1)?.typ == 110 && self.de(c2)?.typ == 110;
        if form != 1 && !lines {
            return Err(format!("entity {seq}: a ruled surface by arc length (form 0) is read between lines only"));
        }
        let (a, b) = (self.ruled_curve(seq, c1, x)?, self.ruled_curve(seq, c2, x)?);
        let made = solidcore_ops::surface::ruled(&a, &b, dirflg == 1).map_err(|e| format!("entity {seq}: ruled surface not made: {e}"))?;
        let face = made.faces.first().ok_or_else(|| format!("entity {seq}: ruled surface not made"))?;
        Net::of_record(face.nurbs.as_deref().unwrap_or(&face.surface)).ok_or_else(|| format!("entity {seq}: ruled surface not made"))
    }

    /// A curve of a ruled surface as solidcore's record curve: a line (110) or a B-spline (126).
    fn ruled_curve(&self, seq: i64, c: i64, x: &Xf) -> R<solidcore_record::brep::Curve> {
        use solidcore_record::brep::Curve;
        let cx = x.then(&self.own_xf(c, 0)?);
        match self.de(c)?.typ {
            110 => Ok(Curve::Line { start: cx.point(self.pt(c, 1)?), end: cx.point(self.pt(c, 4)?) }),
            126 => {
                let nb = self.nurbs_curve(c, &cx)?;
                // The curve is V(0)..V(1) of its knot range (§4.23); a curve that is
                // only a part of it is refused here.
                let (k, m) = (self.i(c, 1)?, self.i(c, 2)?);
                let ends = (|| {
                    let (k, m) = (usize::try_from(k).ok()?, usize::try_from(m).ok()?);
                    let at = 7usize.checked_add(k.checked_add(m)?.checked_add(2)?)?.checked_add(k.checked_add(1)?.checked_mul(4)?)?;
                    let (lo, hi) = (self.n(c, 7 + m).ok()?, self.n(c, 7 + k + 1).ok()?);
                    Some(((lo, hi), (self.n(c, at).ok()?, self.n(c, at + 1).ok()?)))
                })();
                if let Some(((lo, hi), (v0, v1))) = ends {
                    let tol = 1e-9 * (hi - lo).abs().max(f64::MIN_POSITIVE);
                    if !((v0 - lo).abs() <= tol && (v1 - hi).abs() <= tol) {
                        return Err(format!(
                            "entity {seq}: a ruled surface's curve that is part of its B-spline (V(0), V(1) inside its knots) is not read yet"
                        ));
                    }
                }
                Ok(if nb.pts.iter().all(|h| (h[3] - 1.0).abs() <= 1e-12) {
                    Curve::Spline { knots: nb.knots, points: nb.pts.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect() }
                } else {
                    Curve::RationalSpline { knots: nb.knots, homogeneous: nb.pts }
                })
            }
            t => Err(format!("entity {seq}: a ruled surface's curve of type {t} is not read yet")),
        }
    }

    /// The part of the B-spline surface `net` (entity `seq`) between its start and end values;
    /// `None` when that is the whole of it.
    fn used_net(&self, seq: i64, net: &Net) -> Option<Net> {
        let count: usize = net.pts.iter().map(Vec::len).sum();
        let end = 10 + net.s_knots.len() + net.t_knots.len() + 4 * count;
        let (u_range, v_range) = (net.u_range(), net.v_range());
        let given = |i: usize| [end + i, end + i + 1].map(|i| self.n(seq, i).ok());
        let part = match (used_part(&net.s_knots, u_range, given(0)), used_part(&net.t_knots, v_range, given(2))) {
            (Used::Whole, Used::Whole) => return None,
            (Used::Unclear, _) | (_, Used::Unclear) => None,
            (Used::Part(a, b), Used::Whole) => net.piece((a, b), v_range),
            (Used::Whole, Used::Part(a, b)) => net.piece(u_range, (a, b)),
            (Used::Part(a, b), Used::Part(c, d)) => net.piece((a, b), (c, d)),
        };
        part.or_else(|| self.note_unclear(seq))
    }

    /// The control net written as a STEP B-spline surface.
    fn write_net(&mut self, net: &Net) -> u64 {
        let rational = net.weights.iter().flatten().any(|w| (w - 1.0).abs() > 1e-12);
        let mut rows = Vec::with_capacity(net.pts.len());
        let mut wrows = Vec::with_capacity(net.pts.len());
        for (row, wrow) in net.pts.iter().zip(&net.weights) {
            let ids: Vec<String> = row.iter().map(|p| format!("#{}", self.o.point(*p))).collect();
            rows.push(format!("({})", ids.join(",")));
            wrows.push(format!("({})", wrow.iter().map(|w| r(*w)).collect::<Vec<_>>().join(",")));
        }
        let (m1, m2) = (net.m1, net.m2);
        let (ms, ks) = Self::knot_text(&net.s_knots);
        let (mt_, kt) = Self::knot_text(&net.t_knots);
        if rational {
            self.o.add(format!(
                "(BOUNDED_SURFACE()B_SPLINE_SURFACE({m1},{m2},({}),.UNSPECIFIED.,.U.,.U.,.U.)B_SPLINE_SURFACE_WITH_KNOTS(({ms}),({mt_}),({ks}),({kt}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
                rows.join(","),
                wrows.join(",")
            ))
        } else {
            self.o.add(format!(
                "B_SPLINE_SURFACE_WITH_KNOTS('',{m1},{m2},({}),.UNSPECIFIED.,.U.,.U.,.U.,({ms}),({mt_}),({ks}),({kt}),.UNSPECIFIED.)",
                rows.join(",")
            ))
        }
    }

    /// Segment `s` made to run from `pa` to `pb`, the vertices its piece meets the pieces before
    /// and after it at. A line is the line between them; a clamped B-spline has its end control
    /// points moved onto them (it ends at them exactly, its shape inside changed by no more than
    /// the gap). Any other curve keeps its ends, and the gap is reported.
    fn closed(&mut self, s: &Seg, pa: V3, pb: V3) -> Seg {
        let gap = norm(sub(s.a, pa)).max(norm(sub(s.b, pb)));
        if gap <= self.tol {
            return *s;
        }
        match s.shape {
            Shape::Line if norm(sub(pb, pa)) > self.tol => {
                let (p, d) = (self.o.point(pa), unit(sub(pb, pa)).unwrap_or([1.0, 0.0, 0.0]));
                let dd = self.o.dir(d);
                let v = self.o.add(format!("VECTOR('',#{dd},{})", r(norm(sub(pb, pa)))));
                let c = self.o.add(format!("LINE('',#{p},#{v})"));
                self.curves.insert(c, (Curve::Line { start: pa, end: pb }, [0.0, 1.0]));
                return Seg::along(c, |t| add(pa, mul(sub(pb, pa), t))).with(Shape::Line);
            }
            Shape::Spline(i) => {
                if let Some(mut nb) = self.splines.get(i).cloned() {
                    let (n, p) = (nb.pts.len(), nb.deg);
                    let clamped = n > p
                        && nb.knots.len() == n + p + 1
                        && nb.knots[..=p].iter().all(|k| *k == nb.knots[0])
                        && nb.knots[n..].iter().all(|k| *k == nb.knots[n + p]);
                    if clamped {
                        // The curve runs from `a` to `b`, or from `b` to `a` when reversed.
                        let (start, end) = if s.rev { (pb, pa) } else { (pa, pb) };
                        for (k, q) in [(0, start), (n - 1, end)] {
                            let w = nb.pts[k][3];
                            nb.pts[k] = [q[0] * w, q[1] * w, q[2] * w, w];
                        }
                        let (t0, t1) = nb.range();
                        let c = self.write_nurbs_curve(&nb);
                        let seg = Seg::along(c, |t| nb.eval(t0 + (t1 - t0) * t).unwrap_or([0.0; 3]));
                        self.splines.push(nb);
                        let seg = seg.with(Shape::Spline(self.splines.len() - 1));
                        return if s.rev { seg.reversed() } else { seg };
                    }
                }
            }
            _ => {}
        }
        let near = if norm(sub(s.a, pa)) >= norm(sub(s.b, pb)) { pa } else { pb };
        self.warn(format!(
            "trim curve pieces miss each other by {} mm at ({}, {}, {}): the gap is left open within the vertex's tolerance",
            r(gap),
            r(near[0]),
            r(near[1]),
            r(near[2])
        ));
        // The curve keeps its ends, but its samples run between the points nearest the joined
        // vertices, as a 504 edge's do, so two faces' copies of it are compared alike.
        let mut out = *s;
        if let Some(geometry) = self.curves.get(&s.curve) {
            let fractions: Vec<f64> = (0..SAMPLES).map(|k| k as f64 / (SAMPLES - 1) as f64).collect();
            let samples = solidcore_ops::curve::edge_vertex_samples(&geometry.0, geometry.1, [pa, pb], gap + self.tol, &fractions);
            if let Some(pts) = samples.ok().and_then(|samples| <[V3; SAMPLES]>::try_from(samples.iter().map(|p| p.point).collect::<Vec<_>>()).ok()) {
                out.pts = pts;
                out.q = pts[SAMPLES / 4];
                out.mid = pts[SAMPLES / 2];
                out.q3 = pts[3 * SAMPLES / 4];
            }
        }
        out
    }

    /// A B-spline (128) or ruled (118) surface with no trim curves of its own, and its natural
    /// boundary (its four edge curves): a B-spline as the part of it between its start and end
    /// values, a ruled surface whole, as it has none.
    fn untrimmed(&mut self, seq: i64, xf: &Xf) -> R<(u64, Vec<Seg>)> {
        let typ = self.de(seq)?.typ;
        if typ != 128 && typ != 118 {
            self.surface(seq, xf)?;
            return Err(format!("entity {seq}: an untrimmed {typ} surface has no boundary"));
        }
        let whole = self.net(seq, xf)?;
        let part = if typ == 128 { self.used_net(seq, &whole) } else { None };
        let (surface, net) = match part {
            Some(part) => (self.write_net(&part), part),
            None => (self.surface(seq, xf)?, whole),
        };
        let (k1, k2) = (net.pts.len().saturating_sub(1), net.pts.first().map_or(0, |r| r.len().saturating_sub(1)));
        // Clamped knot vectors: the boundary rows are the boundary curves.
        let row = |j: usize| -> R<Nurbs> { net.row(j).ok_or_else(|| "boundary cannot be evaluated".into()) };
        let col = |i: usize| -> R<Nurbs> { net.col(i).ok_or_else(|| "boundary cannot be evaluated".into()) };
        // Counter-clockwise in parameter space: v = v0 forward, u = u1 forward, v = v1 back, u = u0 back.
        let curves = [(row(0)?, false), (col(k1)?, false), (row(k2)?, true), (col(0)?, true)];
        let mut out = Vec::new();
        for (nb, rev) in curves {
            let (t0, t1) = nb.range();
            let ev = |t: f64| nb.eval(t0 + (t1 - t0) * t);
            let (Some(a), Some(b), Some(mid)) = (ev(0.0), ev(1.0), ev(0.5)) else { return Err("boundary cannot be evaluated".into()) };
            if norm(sub(a, b)) <= self.tol && norm(sub(a, mid)) <= self.tol {
                continue; // a pole
            }
            let c = self.write_nurbs_curve(&nb);
            let seg = Seg::along(c, |t| ev(t).unwrap_or([0.0; 3])).with(Shape::Spline(self.splines.len()));
            self.splines.push(nb.clone());
            out.push(if rev { seg.reversed() } else { seg });
        }
        Ok((surface, out))
    }
}

/// Probe both copies against the kernel's exact bounded curve projection. Probe parameters
/// need not agree; endpoints must agree in either direction within the file's tolerance.
fn same_curve(a: &[V3], ac: &(Curve, [f64; 2]), b: &[V3], bc: &(Curve, [f64; 2]), tol: f64) -> bool {
    let ends = |x: &[V3], y: &[V3]| {
        x.first().zip(y.first()).is_some_and(|(p, q)| norm(sub(*p, *q)) <= tol)
            && x.last().zip(y.last()).is_some_and(|(p, q)| norm(sub(*p, *q)) <= tol)
    };
    let mut reversed = b.to_vec();
    reversed.reverse();
    let on = |points: &[V3], c: &(Curve, [f64; 2])| {
        points
            .iter()
            .all(|p| solidcore_ops::curve::closest_point_over(&c.0, c.1, *p, tol).ok().flatten().is_some_and(|q| norm(sub(*p, q.point)) <= tol))
    };
    (ends(a, b) || ends(a, &reversed)) && on(a, bc) && on(b, ac)
}

/// An edge after sewing: STEP curve, end vertices, sample points (curve direction).
struct Edge {
    curve: u64,
    /// The curve runs from `v[1]` to `v[0]`.
    rev: bool,
    v: [usize; 2],
    /// Points along the curve, in the direction of the segment the edge was made from.
    pts: [V3; SAMPLES],
}

/// A face being assembled: surface, sense, loops of (edge, forward), colour.
struct FaceB {
    surface: u64,
    sense: bool,
    loops: Vec<Vec<(usize, bool)>>,
    color: Option<[f32; 3]>,
    /// The name of the surface it was read from, when it is a surface of its own (#30372).
    name: Option<String>,
    /// The surface it was read from is a surface of its own that the file hides.
    hidden: bool,
}

struct Sewer {
    tol: f64,
    verts: Vec<V3>,
    grid: HashMap<[i64; 3], Vec<usize>>,
    edges: Vec<Edge>,
    by_ends: HashMap<(usize, usize), Vec<usize>>,
}

impl Sewer {
    fn key(&self, p: V3) -> [i64; 3] {
        // Neighbouring buckets are this key plus or minus one, so leave room for that: a
        // coordinate near f64's range saturates the cast and the addition would overflow.
        let c = |x: f64| (x / self.tol).floor().clamp(-9e15, 9e15) as i64;
        [c(p[0]), c(p[1]), c(p[2])]
    }
    /// The vertex within the tolerance of `p`, if there is one.
    fn find(&self, p: V3) -> Option<usize> {
        let key = self.key(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = self.grid.get(&[key[0] + dx, key[1] + dy, key[2] + dz]) {
                        for &i in list {
                            if self.verts.get(i).is_some_and(|q| norm(sub(*q, p)) <= self.tol) {
                                return Some(i);
                            }
                        }
                    }
                }
            }
        }
        None
    }
    fn vertex(&mut self, p: V3) -> usize {
        if let Some(i) = self.find(p) {
            return i;
        }
        let key = self.key(p);
        self.verts.push(p);
        self.grid.entry(key).or_default().push(self.verts.len() - 1);
        self.verts.len() - 1
    }
    /// The edge for a segment (an existing one when another face already has it) and whether
    /// the segment runs along it.
    fn edge(&mut self, s: &Seg, t: &Tr) -> (usize, bool) {
        let (a, b) = (self.vertex(s.a), self.vertex(s.b));
        self.edge_between(s, a, b, t)
    }
    /// [`Sewer::edge`] for a segment from vertex `a` to vertex `b`.
    fn edge_between(&mut self, s: &Seg, a: usize, b: usize, t: &Tr) -> (usize, bool) {
        let key = (a.min(b), a.max(b));
        if let Some(list) = self.by_ends.get(&key) {
            for &e in list {
                let Some(ed) = self.edges.get(e) else { continue };
                let (Some(ac), Some(bc)) = (t.curves.get(&ed.curve), t.curves.get(&s.curve)) else { continue };
                // Main's window for a shared edge's copies; every probe must still lie on the
                // other copy, which tells a half circle from its chord.
                if !same_curve(&ed.pts, ac, &s.pts, bc, 10.0 * self.tol + 1e-9) {
                    continue;
                }
                let fwd = if a != b {
                    ed.v[0] == a
                } else {
                    // A closed edge: which way round does the segment go the edge's curve?
                    solidcore_ops::curve::closed_runs_forward(&ac.0, ac.1, &bc.0, bc.1).is_ok_and(|forward| forward != (ed.rev != s.rev))
                };
                return (e, fwd);
            }
        }
        self.edges.push(Edge { curve: s.curve, rev: s.rev, v: [a, b], pts: s.pts });
        let e = self.edges.len() - 1;
        self.by_ends.entry(key).or_default().push(e);
        (e, true)
    }
}

/// Faces flipped so that every shared edge is used once each way (the trimmed surfaces of a
/// shell need not agree on their normals).
fn orient(faces: &mut [FaceB]) {
    let mut uses: HashMap<usize, Vec<(usize, bool)>> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for &(e, d) in f.loops.iter().flatten() {
            uses.entry(e).or_default().push((fi, d));
        }
    }
    let mut flip: Vec<Option<bool>> = vec![None; faces.len()];
    for start in 0..faces.len() {
        if flip[start].is_some() {
            continue;
        }
        flip[start] = Some(false);
        let mut stack = vec![start];
        while let Some(fi) = stack.pop() {
            let fl = flip[fi].unwrap_or(false);
            let Some(f) = faces.get(fi) else { continue };
            for &(e, d) in f.loops.iter().flatten() {
                let d = d != fl;
                for &(g, dg) in uses.get(&e).into_iter().flatten() {
                    if g == fi || flip[g].is_some() {
                        continue;
                    }
                    // Neighbour must run the edge the other way.
                    flip[g] = Some(dg == d);
                    stack.push(g);
                }
            }
        }
    }
    for (f, fl) in faces.iter_mut().zip(flip) {
        if fl == Some(true) {
            f.sense = !f.sense;
            for l in &mut f.loops {
                l.reverse();
                for x in l.iter_mut() {
                    x.1 = !x.1;
                }
            }
        }
    }
}

fn color_of(t: &Tr, seq: i64) -> Option<[f32; 3]> {
    let de = t.de(seq).ok()?;
    match de.color {
        c if c < 0 => {
            let p = -c;
            if t.de(p).ok()?.typ != 314 {
                return None;
            }
            let ch = |i: usize| t.n(p, i).ok().map(|x| (x / 100.0).clamp(0.0, 1.0) as f32);
            Some([ch(1)?, ch(2)?, ch(3)?])
        }
        1 => Some([0.0, 0.0, 0.0]),
        2 => Some([1.0, 0.0, 0.0]),
        3 => Some([0.0, 1.0, 0.0]),
        4 => Some([0.0, 0.0, 1.0]),
        5 => Some([1.0, 1.0, 0.0]),
        6 => Some([1.0, 0.0, 1.0]),
        7 => Some([0.0, 1.0, 1.0]),
        8 => Some([1.0, 1.0, 1.0]),
        _ => None,
    }
}

/// Write faces sewn by `sw` as a shell; the shell's id and whether it closes.
fn write_shell(o: &mut Out, sw: &Sewer, faces: &[FaceB], styles: &mut Vec<(u64, [f32; 3])>) -> (u64, bool) {
    // Vertices are written as the shell's edges use them (a sewer may hold several shells).
    let mut vids: HashMap<usize, u64> = HashMap::new();
    let mut vertex = |o: &mut Out, i: usize| -> Option<u64> {
        if let Some(id) = vids.get(&i) {
            return Some(*id);
        }
        let c = o.point(*sw.verts.get(i)?);
        let id = o.add(format!("VERTEX_POINT('',#{c})"));
        vids.insert(i, id);
        Some(id)
    };
    let mut eids: HashMap<usize, u64> = HashMap::new();
    let mut count: HashMap<usize, (usize, usize)> = HashMap::new();
    for &(e, d) in faces.iter().flat_map(|f| f.loops.iter().flatten()) {
        let c = count.entry(e).or_insert((0, 0));
        if d {
            c.0 += 1;
        } else {
            c.1 += 1;
        }
    }
    let mut fids = Vec::new();
    for f in faces {
        let mut bounds = Vec::new();
        for (k, l) in f.loops.iter().enumerate() {
            let mut oes = Vec::new();
            for &(e, d) in l {
                let Some(ed) = sw.edges.get(e) else { continue };
                let id = match eids.get(&e) {
                    Some(id) => *id,
                    None => {
                        let (Some(a), Some(b)) = (vertex(o, ed.v[0]), vertex(o, ed.v[1])) else { continue };
                        let id = o.add(format!("EDGE_CURVE('',#{a},#{b},#{},{})", ed.curve, if ed.rev { ".F." } else { ".T." }));
                        eids.insert(e, id);
                        id
                    }
                };
                oes.push(format!("#{}", o.add(format!("ORIENTED_EDGE('',*,*,#{id},{})", if d { ".T." } else { ".F." }))));
            }
            if oes.is_empty() {
                continue;
            }
            let lp = o.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
            let kind = if k == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            bounds.push(format!("#{}", o.add(format!("{kind}('',#{lp},.T.)"))));
        }
        if bounds.is_empty() {
            continue;
        }
        let id = o.add(format!("ADVANCED_FACE('',({}),#{},{})", bounds.join(","), f.surface, if f.sense { ".T." } else { ".F." }));
        if let Some(c) = f.color {
            styles.push((id, c));
        }
        fids.push(format!("#{id}"));
    }
    let closed = !count.is_empty() && count.values().all(|c| *c == (1, 1));
    let kind = if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" };
    (o.add(format!("{kind}('',({}))", fids.join(","))), closed)
}

/// IGES text restated as a STEP exchange (millimetres), with what could not be read.
/// This was the one importer stage outside every panic guard, so a panic here reached the CLI
/// and the wasm build, where nothing catches it.
pub fn iges_to_step(text: &str) -> std::result::Result<(String, Vec<String>), String> {
    iges_to_step_bytes(text.as_bytes(), &utf8_field)
}

/// Restate raw IGES cards as STEP. The caller supplies the file's text decoder for field values.
pub fn iges_to_step_bytes(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> R<(String, Vec<String>)> {
    let _span = solidcraft_profile::span("import", "iges.to_step");
    crate::guard("IGES import", || translate(bytes, decode).map_err(crate::KernelError::Invalid)).map_err(|e| match e {
        crate::KernelError::Invalid(m) => m,
        other => other.to_string(),
    })
}

fn translate(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> std::result::Result<(String, Vec<String>), String> {
    if bytes.len() > max_bytes() {
        return Err("IGES file too large".into());
    }
    let f = solidcraft_profile::scope("import", "iges.parse", || parse(bytes, decode))?;
    let tol = (f.resolution * f.unit).clamp(1e-6, 0.05).max(1e-5);
    let mut t = Tr {
        f: &f,
        o: Out { lines: Vec::new() },
        warnings: f.warnings.clone(),
        tol,
        surf_cache: HashMap::new(),
        curve_work: 0,
        composites: Vec::new(),
        splines: Vec::new(),
        curves: HashMap::new(),
        whole: false,
        unclear: RefCell::default(),
    };
    // Header: units and context.
    let mm = t.o.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let rad = t.o.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let sr = t.o.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let unc = t.o.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),#{mm},'distance_accuracy_value','')", r(tol)));
    let ctx = t.o.add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr}))REPRESENTATION_CONTEXT('',''))"
    ));
    let mut seqs: Vec<usize> = f.des.keys().copied().collect();
    seqs.sort();
    // Entities used by others (a B-rep's faces, a trimmed surface's curves) are not roots;
    // physically dependent entities have status digits 01 in columns 3–4, but files are lax:
    // collect references instead.
    let assembly = assembly::Assembly::read(&t, &seqs)?;
    let mut solids = HashMap::new();
    let mut styles: Vec<(u64, [f32; 3])> = Vec::new();
    let mut n = 0usize;
    let mut fallback = String::new();
    let watch = crate::watch::current();
    let held = shells_held_by_solids(&t, &seqs)?;
    for &s in &seqs {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err("IGES import cancelled".into());
        }
        let Some(de) = f.des.get(&s) else { continue };
        let free_shell = de.typ == 514 && !held.contains(&(s as i64));
        if de.typ != 186 && !free_shell {
            continue;
        }
        n += 1;
        let name = if let Some(name) = assembly::entity_name(&f, s) {
            name
        } else {
            fallback.clear();
            let _ = write!(fallback, "Body{n}");
            fallback.as_str()
        };
        let read = if free_shell { shell_body(&mut t, s as i64, &mut styles) } else { brep(&mut t, s as i64, &mut styles) };
        match read {
            Ok((id, color)) => {
                if let Some(l) = t.o.lines.get_mut(id as usize - 1) {
                    *l = l.replacen("('',", &format!("('{}',", name.replace('\'', "''")), 1);
                }
                if let Some(c) = color {
                    styles.push((id, c));
                }
                solids.insert(s, id);
            }
            Err(e) => t.warn(format!("solid {name}, {}: not read: {e}", t.describe(s))),
        }
    }
    assembly.write(&mut t, &seqs, &solids, &mut styles, ctx)?;
    note_free_wireframe(&mut t, &seqs);
    note_unclear_parts(&mut t);
    for (item, c) in styles {
        let rgb = t.o.add(format!("COLOUR_RGB('',{},{},{})", r(c[0] as f64), r(c[1] as f64), r(c[2] as f64)));
        let fasc = t.o.add(format!("FILL_AREA_STYLE_COLOUR('',#{rgb})"));
        let fas = t.o.add(format!("FILL_AREA_STYLE('',(#{fasc}))"));
        let ssfa = t.o.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let sss = t.o.add(format!("SURFACE_SIDE_STYLE('',(#{ssfa}))"));
        let ssu = t.o.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
        let psa = t.o.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
        t.o.add(format!("STYLED_ITEM('color',(#{psa}),#{item})"));
    }
    // The global section's native system ID (field 5) is the file's originating system.
    let native = header_system(&f.native_system).replace('\'', "''");
    let mut s = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('IGES import'),'2;1');\nFILE_NAME('','',(''),(''),'SolidCraft IGES','{}','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n",
        native.trim()
    );
    for (i, l) in t.o.lines.iter().enumerate() {
        let _ = writeln!(s, "#{}={l};", i + 1);
    }
    s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok((s, t.warnings))
}

/// Says which B-splines were read whole because their start and end values name no part of them,
/// or solidcore refused the cut: one line for the whole file, kept past the cap on warnings.
fn note_unclear_parts(t: &mut Tr) {
    let unclear = t.unclear.take();
    let Some(first) = unclear.first().and_then(|s| usize::try_from(*s).ok()) else { return };
    let (count, whose) = if unclear.len() == 1 { ("1 B-spline".into(), "its") } else { (format!("{} B-splines", unclear.len()), "their") };
    let note = format!("{count} could not be cut to {whose} start and end values and came in whole (the first is {})", t.describe(first));
    t.warnings.push(note);
}

/// Says what the file holds that this reader has no use for: curves, points and annotations that
/// no other entity points at (a curve a face is trimmed by, or a note's leader, is used). The
/// reader takes solids and surfaces only, so free wireframe geometry was left out without a word.
/// An integer in any other entity's parameters that is this entity's number counts as a pointer
/// to it, whatever the field: that can only hide an entity from the note, never add one.
fn note_free_wireframe(t: &mut Tr, seqs: &[usize]) {
    let mut used = std::collections::HashSet::new();
    for (&seq, params) in &t.f.params {
        for token in params.iter().skip(1) {
            if let Some(id) = int(token).and_then(|x| usize::try_from(x.unsigned_abs()).ok()).filter(|id| *id != seq && t.f.des.contains_key(id)) {
                used.insert(id);
            }
        }
    }
    // Curves, points and annotations: how many, and the first of all.
    let (mut curves, mut points, mut notes) = (0usize, 0usize, 0usize);
    let mut first = None;
    for &seq in seqs {
        let Some(de) = t.f.des.get(&seq) else { continue };
        if used.contains(&seq) {
            continue;
        }
        match de.typ {
            // Copious data drawn on a view: centre lines, section hatching and witness lines.
            106 if matches!(de.form, 20 | 21 | 31..=38 | 40) => notes += 1,
            100 | 102 | 104 | 106 | 110 | 112 | 126 | 130 => curves += 1,
            116 => points += 1,
            202..=230 => notes += 1,
            _ => continue,
        }
        first.get_or_insert(seq);
    }
    let Some(first) = first else { return };
    let plural = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
    let parts: Vec<String> =
        [plural(curves, "free curve", "free curves"), plural(points, "free point", "free points"), plural(notes, "annotation", "annotations")]
            .into_iter()
            .flatten()
            .collect();
    // One line for the whole file, kept past the cap on warnings: a file with that many is the one
    // whose missing geometry most needs saying.
    let note = format!("{} not read: IGES import reads solids and surfaces (the first is {})", parts.join(", "), t.describe(first));
    t.warnings.push(note);
}

/// Sew surfaces within their owning group, keeping different parts separate: each body made, and
/// whether the file hides all its surfaces.
fn sew_surfaces(
    t: &mut Tr,
    seqs: impl Iterator<Item = usize>,
    name: &str,
    styles: &mut Vec<(u64, [f32; 3])>,
    faces: &mut Vec<FaceB>,
    sw: &mut Sewer,
) -> R<Vec<(u64, bool)>> {
    faces.clear();
    sw.verts.clear();
    sw.grid.clear();
    sw.edges.clear();
    sw.by_ends.clear();
    let watch = crate::watch::current();
    let mut drafts = Vec::new();
    for seq in seqs {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err("IGES import cancelled".into());
        }
        match trimmed(t, sw.tol, seq as i64) {
            Ok(face) => drafts.push(face),
            Err(e) => t.warn(format!("surface {}: not read: {e}", t.describe(seq))),
        }
    }
    faces.extend(sew(t, sw, drafts));
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    orient(faces);
    // Faces that share no edge, directly or through others, are separate bodies: one shell of
    // two lumps is closed edge by edge but not a solid.
    let pieces = connected(faces);
    let group = name.replace('\'', "''");
    let mut items = Vec::with_capacity(pieces.len());
    for (k, piece) in pieces.into_iter().enumerate() {
        let (shell, closed) = write_shell(&mut t.o, sw, &piece, styles);
        // A body whose surfaces all carry one name takes it, as a solid takes its own (#30372);
        // otherwise it is named after its group, numbered.
        let own = piece.first().and_then(|f| f.name.as_deref()).filter(|n| piece.iter().all(|f| f.name.as_deref() == Some(*n)));
        let name = match own {
            Some(own) => own.replace('\'', "''"),
            None if k == 0 => group.clone(),
            None => format!("{group} {}", k + 1),
        };
        let hidden = piece.iter().all(|f| f.hidden);
        let item = if closed {
            t.o.add(format!("MANIFOLD_SOLID_BREP('{name}',#{shell})"))
        } else {
            t.warn(format!("the surfaces do not close into a solid: imported as an open body{}", open_edges_text(sw, &piece)));
            t.o.add(format!("SHELL_BASED_SURFACE_MODEL('{name}',(#{shell}))"))
        };
        items.push((item, hidden));
    }
    Ok(items)
}

/// A gap in millimetres for a message: three decimals, or three significant digits when small.
fn gap_text(g: f64) -> String {
    if g >= 0.01 { format!("{g:.3}") } else { format!("{g:.3e}") }
}

/// What keeps `faces` from closing: edges without one use in each direction, and how far apart the nearest
/// of their ends are, so that a gap wider than the sewing tolerance is named (empty when every
/// edge is shared).
fn open_edges_text(sw: &Sewer, faces: &[FaceB]) -> String {
    let mut uses: HashMap<usize, (usize, usize)> = HashMap::new();
    for &(e, d) in faces.iter().flat_map(|f| f.loops.iter().flatten()) {
        let c = uses.entry(e).or_insert((0, 0));
        if d {
            c.0 += 1;
        } else {
            c.1 += 1;
        }
    }
    let mut loose: Vec<usize> = uses.iter().filter(|(_, c)| **c != (1, 1)).map(|(e, _)| *e).collect();
    loose.sort_unstable();
    if loose.is_empty() {
        return String::new();
    }
    let mut ends: Vec<usize> = loose.iter().filter_map(|e| sw.edges.get(*e)).flat_map(|ed| ed.v).collect();
    ends.sort_unstable();
    ends.dedup();
    let count = format!("{} edge{} without one face use in each direction", loose.len(), if loose.len() == 1 { " is" } else { "s are" });
    // Diagnostics must not turn a large open boundary into quadratic import work.
    // At most 1024 * 1023 distances; retain the edge count for larger boundaries.
    if ends.len() > 1024 {
        return format!(" ({count}; nearest-end distances omitted for a large boundary)");
    }
    // Each loose end's distance to the nearest other loose end.
    let mut near: Vec<f64> = Vec::new();
    for &a in &ends {
        let Some(pa) = sw.verts.get(a) else { continue };
        let nearest = ends.iter().filter(|b| **b != a).filter_map(|b| sw.verts.get(*b)).map(|pb| norm(sub(*pa, *pb))).fold(f64::INFINITY, f64::min);
        if nearest.is_finite() {
            near.push(nearest);
        }
    }
    if near.is_empty() {
        return format!(" ({count})");
    }
    let (lo, hi) = near.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), g| (lo.min(*g), hi.max(*g)));
    format!(
        " ({count}; their nearest unmatched ends are {} mm (smallest) to {} mm (largest) apart, sewing tolerance {} mm)",
        gap_text(lo),
        gap_text(hi),
        gap_text(sw.tol)
    )
}

/// The faces in groups that share edges, taken out of `faces`.
fn connected(faces: &mut Vec<FaceB>) -> Vec<Vec<FaceB>> {
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    let root = |parent: &[usize], mut i: usize| {
        while let Some(&p) = parent.get(i).filter(|p| **p != i) {
            i = p;
        }
        i
    };
    let mut first: HashMap<usize, usize> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for &(e, _) in f.loops.iter().flatten() {
            let other = *first.entry(e).or_insert(fi);
            let (a, b) = (root(&parent, fi), root(&parent, other));
            if let Some(x) = parent.get_mut(a) {
                *x = b;
            }
        }
    }
    // In file order: a group comes where its first face does.
    let mut slot: HashMap<usize, usize> = HashMap::new();
    let mut out: Vec<Vec<FaceB>> = Vec::new();
    let roots: Vec<usize> = (0..faces.len()).map(|i| root(&parent, i)).collect();
    for (f, r) in faces.drain(..).zip(roots) {
        let k = *slot.entry(r).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        if let Some(g) = out.get_mut(k) {
            g.push(f);
        }
    }
    out
}

/// A face read from a trimmed or bounded surface, its loops not yet sewn.
struct Draft {
    surface: u64,
    loops: Vec<Vec<Seg>>,
    color: Option<[f32; 3]>,
    /// The surface entity's name, or else its underlying surface's ([`assembly::entity_name`]).
    name: Option<String>,
    /// The file hides the surface entity.
    hidden: bool,
}

/// Gaps between the pieces of a trim loop wider than this (mm) are left open: past it, the ends
/// may be different corners of the model rather than one corner written loosely.
const MAX_TRIM_GAP: f64 = 0.1;
/// ...and a gap must also be at most this share of the shorter piece on either side.
const MAX_TRIM_GAP_SHARE: f64 = 0.05;

/// Faces read from trimmed surfaces, sewn by their shared edges. A boundary loop is one closed
/// curve: each piece ends where the next one starts (IGES 5.3, 4.24 composite curve, and
/// 4.34/4.35 a trimmed surface's boundaries are closed curves). Some exporters write each
/// piece's model-space curve separately, and consecutive pieces can then miss by a few
/// micrometres to a tenth of a millimetre, well past the file's stated resolution. Each meeting
/// point of two pieces is then still one vertex, unless the gap is wider than `MAX_TRIM_GAP` or
/// not small next to its pieces (`MAX_TRIM_GAP_SHARE`): past that the ends may be different
/// corners of the model, and the gap stays open. The vertex goes where most of the piece ends
/// meeting there agree (the neighbouring faces at that corner), and a piece that misses it is
/// made to end there ([`Tr::closed`]): the edges then meet at their vertices exactly, as the
/// file means them to, and the sewing tolerance stays the file's.
fn sew(t: &mut Tr, sw: &mut Sewer, faces: Vec<Draft>) -> Vec<FaceB> {
    // Every piece's end vertices, then the vertices each meeting point joins made one.
    let ends: Vec<Vec<Vec<[usize; 2]>>> =
        faces.iter().map(|f| f.loops.iter().map(|l| l.iter().map(|s| [sw.vertex(s.a), sw.vertex(s.b)]).collect()).collect()).collect();
    let mut same: Vec<usize> = (0..sw.verts.len()).collect();
    fn root(same: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = same.get(i) {
            if p == i {
                break;
            }
            let up = same.get(p).copied().unwrap_or(p);
            if let Some(slot) = same.get_mut(i) {
                *slot = up;
            }
            i = p;
        }
        i
    }
    // The gaps between loop pieces that are too wide to close.
    let mut open_gaps: Vec<(usize, usize, f64)> = Vec::new();
    for (f, fe) in faces.iter().zip(&ends) {
        for (l, le) in f.loops.iter().zip(fe) {
            for (k, (prev, e)) in l.iter().zip(le).enumerate() {
                let (Some(next), Some(next_ends)) = (l.get((k + 1) % l.len()), le.get((k + 1) % le.len())) else { continue };
                let gap = norm(sub(next.a, prev.b));
                if gap > MAX_TRIM_GAP || gap > MAX_TRIM_GAP_SHARE * prev.length().min(next.length()) {
                    if gap > sw.tol {
                        open_gaps.push((e[1], next_ends[0], gap));
                    }
                    continue;
                }
                let (a, b) = (root(&mut same, e[1]), root(&mut same, next_ends[0]));
                if let Some(slot) = same.get_mut(a.max(b)) {
                    *slot = a.min(b);
                }
            }
        }
    }
    open_gaps.retain(|(a, b, _)| root(&mut same, *a) != root(&mut same, *b));
    if !open_gaps.is_empty() {
        let (lo, hi) = open_gaps.iter().map(|(_, _, g)| g).fold((f64::INFINITY, 0.0f64), |(lo, hi), g| (lo.min(*g), hi.max(*g)));
        t.warn(format!(
            "{} trim-loop joins stay open: their pieces miss each other by {} mm (smallest) to {} mm (largest), more than the sewing tolerance of {} mm and too wide to close",
            open_gaps.len(),
            gap_text(lo),
            gap_text(hi),
            gap_text(sw.tol)
        ));
    }
    // The piece ends at each joined vertex, and the vertex where most of them are.
    let mut at: HashMap<usize, Vec<V3>> = HashMap::new();
    for (f, fe) in faces.iter().zip(&ends) {
        for (l, le) in f.loops.iter().zip(fe) {
            for (s, [a, b]) in l.iter().zip(le) {
                at.entry(root(&mut same, *a)).or_default().push(s.a);
                at.entry(root(&mut same, *b)).or_default().push(s.b);
            }
        }
    }
    for (v, pts) in at {
        let agree = |p: V3| pts.iter().filter(|q| norm(sub(**q, p)) <= sw.tol).count();
        let Some(here) = sw.verts.get(v).copied() else { continue };
        let mut best = (agree(here), here);
        for p in &pts {
            let n = agree(*p);
            if n > best.0 {
                best = (n, *p);
            }
        }
        if let Some(slot) = sw.verts.get_mut(v) {
            *slot = best.1;
        }
    }
    faces
        .into_iter()
        .zip(ends)
        .map(|(f, ends)| {
            let loops = f
                .loops
                .iter()
                .zip(ends)
                .map(|(l, e)| {
                    l.iter()
                        .zip(e)
                        .map(|(s, [a, b])| {
                            let (a, b) = (root(&mut same, a), root(&mut same, b));
                            let (pa, pb) = (sw.verts.get(a).copied().unwrap_or(s.a), sw.verts.get(b).copied().unwrap_or(s.b));
                            let s = t.closed(s, pa, pb);
                            sw.edge_between(&s, a, b, t)
                        })
                        .collect()
                })
                .collect();
            FaceB { surface: f.surface, sense: true, loops, color: f.color, name: f.name, hidden: f.hidden }
        })
        .collect()
}

/// A trimmed (144) or bounded (143) surface, or a bare B-spline (128) or ruled (118) surface, as a face.
fn trimmed(t: &mut Tr, tol: f64, seq: i64) -> R<Draft> {
    let de = t.de(seq)?;
    let xf = t.own_xf(seq, 0)?;
    let color = color_of(t, seq);
    let file = t.f;
    let named = |s: i64| usize::try_from(s).ok().and_then(|s| assembly::entity_name(file, s)).map(str::to_owned);
    let loop_of = |segs: Vec<Seg>| -> Vec<Seg> { segs.into_iter().filter(|s| norm(sub(s.a, s.b)) > tol || norm(sub(s.a, s.mid)) > tol).collect() };
    match de.typ {
        144 => {
            let surf_seq = t.i(seq, 1)?;
            let n1 = t.i(seq, 2)?;
            let n2 = t.i(seq, 3)?.clamp(0, MAX_LIST as i64) as usize;
            let mut loops = Vec::new();
            // Trim curves bound the face, whatever part of the surface its own values name.
            let (surface, outer) =
                if n1 == 0 { t.untrimmed(surf_seq, &xf)? } else { (t.surface(surf_seq, &xf)?, cos_curve(t, t.i(seq, 4)?, &xf, surf_seq)?) };
            loops.push(loop_of(outer));
            for k in 0..n2 {
                let segs = cos_curve(t, t.i(seq, 5 + k)?, &xf, surf_seq)?;
                loops.push(loop_of(segs));
            }
            loops.retain(|l| !l.is_empty());
            if loops.is_empty() {
                return Err("no boundary".into());
            }
            Ok(Draft { surface, loops, color, name: named(seq).or_else(|| named(surf_seq)), hidden: de.blank })
        }
        143 => {
            let surf_seq = t.i(seq, 2)?;
            let surface = t.surface(surf_seq, &xf)?;
            let n = t.i(seq, 3)?.clamp(0, MAX_LIST as i64) as usize;
            let mut loops = Vec::new();
            for k in 0..n {
                let b = t.i(seq, 4 + k)?;
                let segs = boundary_141(t, b, &xf)?;
                loops.push(loop_of(segs));
            }
            loops.retain(|l| !l.is_empty());
            if loops.is_empty() {
                return Err("no boundary".into());
            }
            Ok(Draft { surface, loops, color, name: named(seq).or_else(|| named(surf_seq)), hidden: de.blank })
        }
        _ => {
            let (surface, outer) = t.untrimmed(seq, &Xf::ID)?;
            let l = loop_of(outer);
            Ok(Draft { surface, loops: vec![l], color, name: named(seq), hidden: de.blank })
        }
    }
}

/// The model-space curve of a curve on a surface (142) bounding a trimmed `surface`, its pieces
/// head to tail.
///
/// A curve on a surface is one curve given twice: B in the surface's parameter space and C in
/// model space, both running the same way (C = S∘B). A composite C must run each piece on from
/// the end of the one before, but some exporters write its pieces in order with some of them
/// reversed, so the loop does not close and the face is lost. The pieces are turned to run on,
/// starting where S(B) starts (the end of the first piece there), so the loop also keeps the
/// sense the file gives it (outer loop and holes the opposite ways round).
///
/// Other exporters list the pieces of both curves from the loop's last to its first, each still
/// running the way of the loop. Turning them can't mend that: a full circle, whose ends are one
/// point, shows no side to turn it to. So where the turned pieces don't join and the pieces as
/// written join when the list is read from its end, the list is read from its end.
fn cos_curve(t: &mut Tr, seq: i64, xf: &Xf, surface: i64) -> R<Vec<Seg>> {
    let de = t.de(seq)?;
    if de.typ != 142 {
        return t.curve(seq, xf, 0);
    }
    let x = xf.then(&t.own_xf(seq, 0)?);
    let c = t.i(seq, 4)?;
    if c <= 0 {
        return Err("a curve on a surface without its model-space curve".into());
    }
    let segs = t.curve(c, &x, 0)?;
    let b = t.i(seq, 3).unwrap_or(0);
    let start = if b > 0 { t.param_start(b, 0).and_then(|p| t.surface_point(surface, xf, p[0], p[1])).ok() } else { None };
    let turned = head_to_tail(segs.clone(), start, t.tol);
    if !runs_round(&turned, t.tol) {
        let from_the_end: Vec<Seg> = segs.into_iter().rev().collect();
        if runs_round(&from_the_end, t.tol) {
            return Ok(from_the_end);
        }
    }
    Ok(turned)
}

/// Whether each piece ends where the next one starts, and the last where the first starts,
/// within `tol`.
fn runs_round(segs: &[Seg], tol: f64) -> bool {
    segs.iter().zip(segs.iter().cycle().skip(1)).all(|(s, next)| cad_geom::loop_flatten::within(s.b.into(), next.a.into(), tol))
}

/// Pieces of a composite curve turned so that each starts where the one before ends, the first
/// at the end nearer `start` (when known), else at its end away from the second piece. A closed
/// piece (its ends within `tol`, the sewing tolerance that decides they are one vertex) keeps
/// its direction.
fn head_to_tail(segs: Vec<Seg>, start: Option<V3>, tol: f64) -> Vec<Seg> {
    let from_second = || {
        let (f, n) = (segs.first()?, segs.get(1)?);
        let to_second = |p: V3| norm(sub(p, n.a)).min(norm(sub(p, n.b)));
        Some(if to_second(f.a) < to_second(f.b) { f.b } else { f.a })
    };
    let mut prev = start.or_else(from_second);
    segs.into_iter()
        .map(|s| {
            let s = match prev {
                Some(p) if norm(sub(s.a, s.b)) > tol && norm(sub(s.b, p)) < norm(sub(s.a, p)) => s.reversed(),
                _ => s,
            };
            prev = Some(s.b);
            s
        })
        .collect()
}

/// The model-space curves of a boundary (141), each in its sense.
fn boundary_141(t: &mut Tr, seq: i64, xf: &Xf) -> R<Vec<Seg>> {
    let de = t.de(seq)?;
    if de.typ != 141 {
        return t.curve(seq, xf, 0);
    }
    let x = xf.then(&t.own_xf(seq, 0)?);
    let n = t.i(seq, 4)?.clamp(0, MAX_LIST as i64) as usize;
    let mut out = Vec::new();
    let mut idx = 5;
    for _ in 0..n {
        let c = t.i(seq, idx)?;
        let sense = t.i(seq, idx + 1)?;
        let k = t.i(seq, idx + 2)?.clamp(0, 1024) as usize;
        idx += 3 + k;
        let mut segs = t.curve(c, &x, 0)?;
        if sense == 2 {
            segs = segs.into_iter().rev().map(Seg::reversed).collect();
        }
        out.extend(segs);
    }
    Ok(out)
}

/// A manifold solid B-rep (186): its solid id and colour.
fn brep(t: &mut Tr, seq: i64, face_styles: &mut Vec<(u64, [f32; 3])>) -> R<(u64, Option<[f32; 3]>)> {
    let xf = t.own_xf(seq, 0)?;
    let shell = t.i(seq, 1)?;
    let sof = t.i(seq, 2)? != 0;
    let nv = t.i(seq, 3)?.clamp(0, 10_000) as usize;
    let mut shells = Vec::new();
    let (s0, closed) = brep_shell(t, shell, sof, &xf, face_styles)?;
    if !closed {
        t.warn("a solid's shell does not close");
    }
    shells.push(s0);
    for k in 0..nv {
        let v = t.i(seq, 4 + 2 * k)?;
        let vof = t.i(seq, 5 + 2 * k)? != 0;
        match brep_shell(t, v, vof, &xf, face_styles) {
            Ok((s, _)) => shells.push(s),
            Err(e) => t.warn(format!("void shell not read: {e}")),
        }
    }
    let id = if shells.len() == 1 {
        t.o.add(format!("MANIFOLD_SOLID_BREP('',#{s0})"))
    } else {
        let voids: Vec<String> = shells.iter().skip(1).map(|s| format!("#{s}")).collect();
        t.o.add(format!("BREP_WITH_VOIDS('',#{s0},({}))", voids.join(",")))
    };
    Ok((id, color_of(t, seq)))
}

/// The shells (514) that manifold solid B-reps (186) hold, as outer shell or void: every other
/// shell is a body of its own, as SolidCraft's IGES export writes a surface body.
/// A void count larger than the fields the record holds reads only the fields there are.
fn shells_held_by_solids(t: &Tr, seqs: &[usize]) -> R<std::collections::HashSet<i64>> {
    let mut held = std::collections::HashSet::new();
    let watch = crate::watch::current();
    for &s in seqs {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err("IGES import cancelled".into());
        }
        if t.f.des.get(&s).is_none_or(|de| de.typ != 186) {
            continue;
        }
        let Some(p) = t.f.params.get(&s) else { continue };
        held.extend(p.get(1).and_then(|v| int(v)));
        let nv = p.get(3).and_then(|v| int(v)).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        held.extend(p.iter().skip(4).step_by(2).take(nv).filter_map(|v| int(v)));
    }
    Ok(held)
}

/// A shell (514) that no solid holds: a solid when it closes, else an open body.
fn shell_body(t: &mut Tr, seq: i64, face_styles: &mut Vec<(u64, [f32; 3])>) -> R<(u64, Option<[f32; 3]>)> {
    let xf = t.own_xf(seq, 0)?;
    let (shell, closed) = brep_shell(t, seq, true, &xf, face_styles)?;
    let id = if closed { t.o.add(format!("MANIFOLD_SOLID_BREP('',#{shell})")) } else { t.o.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))")) };
    Ok((id, color_of(t, seq)))
}

/// A B-rep shell (514) of vertex lists (502), edge lists (504), loops (508) and faces (510).
fn brep_shell(t: &mut Tr, seq: i64, outward: bool, xf: &Xf, styles: &mut Vec<(u64, [f32; 3])>) -> R<(u64, bool)> {
    if t.de(seq)?.typ != 514 {
        return Err(format!("entity {seq} is not a shell"));
    }
    let nf = t.i(seq, 1)?.clamp(0, MAX_LIST as i64) as usize;
    let mut sw = Sewer { tol: t.tol, verts: Vec::new(), grid: HashMap::new(), edges: Vec::new(), by_ends: HashMap::new() };
    // Edge-list edges already turned into sewn edges.
    let mut done: HashMap<(i64, i64), (usize, bool)> = HashMap::new();
    let mut faces = Vec::new();
    for k in 0..nf {
        let fseq = t.i(seq, 2 + 2 * k)?;
        let of = t.i(seq, 3 + 2 * k)? != 0;
        match brep_face(t, &mut sw, &mut done, fseq, xf) {
            Ok(mut fb) => {
                // The face's normal: its surface's, flipped when the face or shell says so. Loops
                // run counter-clockwise about the surface normal, so a flipped face reverses them.
                fb.sense = of == outward;
                if !fb.sense {
                    for l in &mut fb.loops {
                        l.reverse();
                        for x in l.iter_mut() {
                            x.1 = !x.1;
                        }
                    }
                }
                faces.push(fb);
            }
            Err(e) => t.warn(format!("face {fseq}: not read: {e}")),
        }
    }
    if faces.is_empty() {
        return Err("no face could be read".into());
    }
    orient(&mut faces);
    Ok(write_shell(&mut t.o, &sw, &faces, styles))
}

fn brep_face(t: &mut Tr, sw: &mut Sewer, done: &mut HashMap<(i64, i64), (usize, bool)>, seq: i64, xf: &Xf) -> R<FaceB> {
    if t.de(seq)?.typ != 510 {
        return Err(format!("entity {seq} is not a face"));
    }
    let surface = t.surface(t.i(seq, 1)?, xf)?;
    let nl = t.i(seq, 2)?.clamp(0, MAX_LIST as i64) as usize;
    let mut loops = Vec::new();
    for k in 0..nl {
        let lseq = t.i(seq, 4 + k)?;
        if t.de(lseq)?.typ != 508 {
            continue;
        }
        let ne = t.i(lseq, 1)?.clamp(0, MAX_LIST as i64) as usize;
        let mut idx = 2;
        let mut l = Vec::new();
        for _ in 0..ne {
            let typ = t.i(lseq, idx)?;
            let list = t.i(lseq, idx + 1)?;
            let ndx = t.i(lseq, idx + 2)?;
            let of = t.i(lseq, idx + 3)? != 0;
            let kp = t.i(lseq, idx + 4)?.clamp(0, 1024) as usize;
            idx += 5 + 2 * kp;
            if typ != 0 {
                continue; // a vertex (a pole): no edge
            }
            let (e, fwd) = match done.get(&(list, ndx)) {
                Some(x) => *x,
                None => {
                    let x = brep_edge(t, sw, list, ndx, xf)?;
                    done.insert((list, ndx), x);
                    x
                }
            };
            l.push((e, fwd == of));
        }
        if !l.is_empty() {
            loops.push(l);
        }
    }
    if loops.is_empty() {
        return Err("no loops".into());
    }
    Ok(FaceB { surface, sense: true, loops, color: color_of(t, seq), name: None, hidden: false })
}

/// Edge `ndx` (1-based) of an edge list (504) as a sewn edge.
fn brep_edge(t: &mut Tr, sw: &mut Sewer, list: i64, ndx: i64, xf: &Xf) -> R<(usize, bool)> {
    if t.de(list)?.typ != 504 {
        return Err(format!("entity {list} is not an edge list"));
    }
    let n = t.i(list, 1)?;
    if ndx < 1 || ndx > n {
        return Err(format!("edge {ndx} of a list of {n}"));
    }
    // `ndx` is at most the list's declared length, which the file chooses: its field numbers are
    // worked out without overflow or wrap-around (a `usize` is 32 bits in the browser build).
    let field = |first: usize, width: usize, k: i64| {
        usize::try_from(k - 1).ok().and_then(|k| k.checked_mul(width)).and_then(|k| k.checked_add(first)).filter(|at| at.checked_add(4).is_some())
    };
    let too_far = || format!("edge {ndx} of a list of {n}");
    let base = field(2, 5, ndx).ok_or_else(too_far)?;
    let curve = t.i(list, base)?;
    let vertex = |t: &Tr, vl: i64, vi: i64| -> R<V3> {
        if t.de(vl)?.typ != 502 {
            return Err(format!("entity {vl} is not a vertex list"));
        }
        let nv = t.i(vl, 1)?;
        if vi < 1 || vi > nv {
            return Err(format!("vertex {vi} of a list of {nv}"));
        }
        let x = xf.then(&t.own_xf(vl, 0)?);
        Ok(x.point(t.pt(vl, field(2, 3, vi).ok_or_else(|| format!("vertex {vi} of a list of {nv}"))?)?))
    };
    let a = vertex(t, t.i(list, base + 1)?, t.i(list, base + 2)?)?;
    let b = vertex(t, t.i(list, base + 3)?, t.i(list, base + 4)?)?;
    // The vertices bound the edge, on a curve that may run past them: it is read whole.
    t.whole = true;
    let segs = t.curve(curve, xf, 0);
    t.whole = false;
    let segs = segs?;
    let [s] = segs.as_slice() else { return Err("composite edge curves are not read".into()) };
    // The edge runs from its start vertex to its end vertex; the curve may run the other way.
    let along = norm(sub(s.a, a)) + norm(sub(s.b, b)) <= norm(sub(s.a, b)) + norm(sub(s.b, a));
    let mut s = if along { *s } else { s.reversed() };
    let geometry = t.curves.get(&s.curve).ok_or_else(|| "edge curve has no geometry".to_string())?;
    let fractions: Vec<f64> = (0..SAMPLES).map(|k| k as f64 / (SAMPLES - 1) as f64).collect();
    // A vertex just off its curve (beyond the file's tolerance) keeps the curve's own samples,
    // as a trim gap does: the edge still sews by its ends instead of failing the import.
    let samples = solidcore_ops::curve::edge_vertex_samples(&geometry.0, geometry.1, [a, b], t.tol, &fractions);
    if let Some(pts) = samples.ok().and_then(|samples| <[V3; SAMPLES]>::try_from(samples.iter().map(|p| p.point).collect::<Vec<_>>()).ok()) {
        s.pts = pts;
        s.q = pts[SAMPLES / 4];
        s.mid = pts[SAMPLES / 2];
        s.q3 = pts[3 * SAMPLES / 4];
    }
    s.a = a;
    s.b = b;
    Ok(sw.edge(&s, t))
}

/// Read IGES text: its solids, or its surfaces sewn into shells, as the STEP reader gives them.
pub fn iges_import(text: &str) -> crate::Result<crate::StepImport> {
    let _span = solidcraft_profile::span("import", "iges.import");
    let (step, warnings) = iges_to_step(text).map_err(crate::KernelError::Invalid)?;
    let mut imp = crate::step_import(&step)?;
    imp.warnings.splice(0..0, warnings);
    imp.schema = "IGES".into();
    Ok(imp)
}

#[cfg(test)]
pub(crate) mod tests;
