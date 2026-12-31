//! Writing ISO 10303-21: a DATA section built entity by entity, and [`crate::geom`] curves and
//! surfaces as ISO 10303-42 entities. Identical geometric entities are written once and shared,
//! as the reader shares them; topological ones are distinct ([`Writer::add_distinct`]).
//! [`topology`] writes a schema 4 record's solids.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt::Write as _;
use std::hash::{BuildHasherDefault, Hasher};

use crate::geom::{
    Associated, Axis1, BSplineCurve, BSplineSurface, Curve, CurveForm, KnotSpec, Logical, P3, Placement, PreferredRep, Surface, SurfaceCurveKind,
    SurfaceForm, Trim, TrimPreference,
};
use crate::p21::Param;
use solidcore_record::step::length_unit::LengthUnit;
use solidcore_record::step::pcurves::WrittenPcurves;

pub mod curves;
pub mod product;
pub mod topology;

/// Room for the longest text a finite `f64` makes: a sign, 17 mantissa digits, `.`, `e`, a sign
/// and three exponent digits (24 in all).
const REAL_MAX: usize = 32;

/// A real as Part 21 writes it: always with a decimal point, exponent as `E`. Part 21 has no
/// form for a value that is not finite: it is written as `0.`, and a [`Writer`] counts every one it
/// writes ([`Writer::non_finite`]) so its caller can refuse the file.
pub fn real(x: f64) -> String {
    let mut o = String::with_capacity(REAL_MAX);
    real_into(x, &mut o);
    o
}

/// [`real`] written straight into `o`: the same bytes, without the one to three `String`s `real`
/// makes for each. A file's every coordinate goes through here ([`param`]), so the export of a
/// large assembly makes none of them.
pub fn real_into(x: f64, o: &mut String) {
    // A whole number (most of a file's: an origin, an axis) needs no search for its shortest
    // form: `{x:?}` writes its digits and `.0`, up to the 1E16 it starts writing exponents at.
    let whole = x as i64;
    if whole as f64 == x && whole.unsigned_abs() < 1_000_000_000_000_000 {
        if x.is_sign_negative() {
            o.push('-');
        }
        int_into(whole.unsigned_abs(), o);
        o.push_str(".0");
        return;
    }
    if !x.is_finite() {
        o.push_str("0.");
        return;
    }
    let mut t = RealText::default();
    if write!(t, "{x:?}").is_ok() {
        real_text(t.as_str(), o);
    } else {
        // Not reachable for a finite `f64` (whose shortest form is 24 bytes at most); keep the
        // bytes exact all the same.
        real_text(&format!("{x:?}"), o);
    }
}

/// The Part 21 form of `{x:?}`'s text `s`: a decimal point in the mantissa, the exponent's `e`
/// written `E`.
fn real_text(s: &str, o: &mut String) {
    match s.split_once('e') {
        Some((m, e)) => {
            o.push_str(m);
            if !m.contains('.') {
                o.push('.');
            }
            o.push('E');
            o.push_str(e);
        }
        None => {
            o.push_str(s);
            if !s.contains('.') {
                o.push('.');
            }
        }
    }
}

/// `{x:?}` taken into a stack buffer of [`REAL_MAX`], so formatting a real allocates nothing.
#[derive(Default)]
struct RealText {
    bytes: [u8; REAL_MAX],
    len: usize,
}

impl RealText {
    fn as_str(&self) -> &str {
        match self.bytes.get(..self.len).map(std::str::from_utf8) {
            Some(Ok(s)) => s,
            _ => "",
        }
    }
}

impl std::fmt::Write for RealText {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(std::fmt::Error)?;
        let slot = self.bytes.get_mut(self.len..end).ok_or(std::fmt::Error)?;
        slot.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// `{i}` written straight into `o`: a file names its entities by the million.
fn int_into(i: u64, o: &mut String) {
    let mut digits = [0; 20]; // `u64::MAX` has 20
    let (mut rest, mut unused) = (i, digits.len());
    for digit in digits.iter_mut().rev() {
        *digit = b'0' + (rest % 10) as u8;
        unused -= 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if let Some(Ok(text)) = digits.get(unused..).map(std::str::from_utf8) {
        o.push_str(text);
    }
}

/// A string literal: quotes doubled, non-ASCII as `\X2\` runs (UCS-2, four hex digits) for the
/// Basic Multilingual Plane and `\X4\` runs (eight hex digits) above it.
pub fn string(s: &str) -> String {
    let mut o = String::new();
    string_into(s, &mut o);
    o
}

/// [`string`] written straight into `o`.
fn string_into(s: &str, o: &mut String) {
    o.push('\'');
    for c in s.chars() {
        match c {
            '\'' => o.push_str("''"),
            '\\' => o.push_str("\\\\"),
            c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
            c if c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c if u32::from(c) <= 0xFFFF => {
                let _ = write!(o, "\\X2\\{:04X}\\X0\\", u32::from(c));
            }
            c => {
                let _ = write!(o, "\\X4\\{:08X}\\X0\\", u32::from(c));
            }
        }
    }
    o.push('\'');
}

/// Writes `p` into `o` and adds to `non_finite` the reals in it (lists and typed values included)
/// that are not finite.
fn param(p: &Param, o: &mut String, non_finite: &mut usize) {
    match p {
        Param::Int(i) => {
            if *i < 0 {
                o.push('-');
            }
            int_into(i.unsigned_abs(), o);
        }
        Param::Real(x) => {
            *non_finite += usize::from(!x.is_finite());
            real_into(*x, o);
        }
        Param::Str(s) => string_into(s, o),
        Param::Enum(e) => {
            o.push('.');
            o.push_str(e);
            o.push('.');
        }
        Param::Ref(r) => {
            o.push('#');
            int_into(*r, o);
        }
        Param::List(v) => record("", v, o, non_finite),
        Param::Typed(name, v) => record(name, v, o, non_finite),
        Param::Binary(b) => {
            o.push('"');
            o.push_str(b);
            o.push('"');
        }
        Param::Null => o.push('$'),
        Param::Derived => o.push('*'),
    }
}

/// `name(v)`: an entity's record, a typed value, or a list where `name` is empty.
fn record(name: &str, v: &[Param], o: &mut String, non_finite: &mut usize) {
    o.push_str(name);
    o.push('(');
    for (i, p) in v.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        param(p, o, non_finite);
    }
    o.push(')');
}

/// A hash of an entity's text: eight bytes at a time, each step a multiplication to 128 bits
/// whose halves are folded together. It only says where to look, the text found there being
/// compared, so it has no key.
fn text_hash(text: &[u8]) -> u64 {
    const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
    let fold = |x: u64| {
        let product = u128::from(x) * u128::from(MIX);
        (product >> 64) as u64 ^ product as u64
    };
    let (words, rest) = text.as_chunks::<8>();
    let mut hash = MIX ^ text.len() as u64;
    for word in words {
        hash = fold(hash ^ u64::from_le_bytes(*word));
    }
    let rest = rest.iter().fold(0u64, |rest, byte| (rest << 8) | u64::from(*byte));
    fold(hash ^ rest)
}

/// Hashes a key that is a [`text_hash`] already: it is its own hash.
#[derive(Default)]
struct Hashed(u64);

impl Hasher for Hashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0 = text_hash(bytes);
    }

    fn write_u64(&mut self, hash: u64) {
        self.0 = hash;
    }
}

/// A DATA section under construction. Entities are numbered from 1 in the order they are added;
/// adding an entity identical to an earlier one returns the earlier one's id.
///
/// The entities are written into one text, the file's own: a large assembly has millions, and no
/// text is made for each of them or copied after it.
#[derive(Default)]
pub struct Writer {
    /// What comes before the entities ([`Writer::after`]), then each entity's line, `#id=body;`.
    text: String,
    /// Where the first entity's line starts in `text`.
    data: usize,
    /// Where each entity's line starts in `text`, in the order of the ids.
    lines: Vec<usize>,
    /// The shared entities' ids by their body's [`text_hash`], or the next free hash after it
    /// when entities of another text have it.
    shared: HashMap<u64, u64, BuildHasherDefault<Hashed>>,
    non_finite: usize,
}

/// The body of entity `id`, which is not the last line started.
fn body<'t>(text: &'t str, lines: &[usize], id: u64) -> Option<&'t str> {
    let next = usize::try_from(id).ok()?;
    // `#`, the id's digits and `=` before it, `;` and a line end after it.
    let start = lines.get(next.checked_sub(1)?)? + id.checked_ilog10()? as usize + 3;
    text.get(start..lines.get(next)?.checked_sub(2)?)
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// A DATA section written after `head`, in one text ([`Writer::into_text`]).
    pub fn after(head: String) -> Self {
        Self { data: head.len(), text: head, ..Self::default() }
    }

    /// Starts the next entity's line; where its body starts in the text.
    fn begin(&mut self) -> usize {
        self.lines.push(self.text.len());
        self.text.push('#');
        int_into(self.lines.len() as u64, &mut self.text);
        self.text.push('=');
        self.text.len()
    }

    /// Ends the line started, an entity of its own.
    fn end(&mut self) -> u64 {
        self.text.push_str(";\n");
        self.lines.len() as u64
    }

    /// Ends the line started, whose body starts at `start`, or takes it back when an earlier
    /// shared entity has the same body.
    fn end_shared(&mut self, start: usize) -> u64 {
        let id = self.lines.len() as u64;
        let written = self.text.get(start..).unwrap_or_default();
        let mut hash = text_hash(written.as_bytes());
        let earlier = loop {
            match self.shared.entry(hash) {
                Entry::Vacant(free) => {
                    free.insert(id);
                    break None;
                }
                Entry::Occupied(used) if body(&self.text, &self.lines, *used.get()) == Some(written) => break Some(*used.get()),
                Entry::Occupied(_) => hash = hash.wrapping_add(1),
            }
        };
        let Some(earlier) = earlier else {
            return self.end();
        };
        if let Some(line) = self.lines.pop() {
            self.text.truncate(line);
        }
        earlier
    }

    /// A simple entity instance, shared with an identical earlier one.
    pub fn add(&mut self, name: &str, p: &[Param]) -> u64 {
        let start = self.begin();
        record(name, p, &mut self.text, &mut self.non_finite);
        self.end_shared(start)
    }

    /// [`Writer::add`] of an entity with an empty name and a list of reals: the points and
    /// directions that are most of a file, without a [`Param`] for each number.
    fn add_coords(&mut self, name: &str, coords: &[f64]) -> u64 {
        let start = self.begin();
        self.text.push_str(name);
        self.text.push_str("('',(");
        for (i, x) in coords.iter().enumerate() {
            if i > 0 {
                self.text.push(',');
            }
            self.non_finite += usize::from(!x.is_finite());
            real_into(*x, &mut self.text);
        }
        self.text.push_str("))");
        self.end_shared(start)
    }

    /// A simple entity instance of its own, even when an identical one exists: an entity whose
    /// identity matters (two vertices at one point are two vertices; a product is one product).
    pub fn add_distinct(&mut self, name: &str, p: &[Param]) -> u64 {
        self.begin();
        record(name, p, &mut self.text, &mut self.non_finite);
        self.end()
    }

    /// A complex entity instance; its records are written in alphabetical order, as Part 21 asks.
    pub fn add_complex(&mut self, records: &[(&str, Vec<Param>)]) -> u64 {
        let mut sorted: Vec<&(&str, Vec<Param>)> = records.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let start = self.begin();
        self.text.push('(');
        for (name, p) in sorted {
            record(name, p, &mut self.text, &mut self.non_finite);
        }
        self.text.push(')');
        self.end_shared(start)
    }

    /// How many reals that are not finite were written so far (each as `0.`). A file with any is
    /// not the geometry it was given.
    pub fn non_finite(&self) -> usize {
        self.non_finite
    }

    /// Entities added so far.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The DATA section's entity lines.
    pub fn data(&self) -> String {
        self.text.get(self.data..).unwrap_or_default().to_string()
    }

    /// The whole text: what it was written after ([`Writer::after`]) and the entity lines.
    pub fn into_text(self) -> String {
        self.text
    }

    /// A whole exchange file around the entities written so far.
    pub fn file(&self, name: &str, schema: &str) -> String {
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME({},'',(''),(''),'','','');\nFILE_SCHEMA(({}));\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            string(name),
            string(schema),
            self.data()
        )
    }
}

fn s() -> Param {
    Param::Str(String::new())
}
fn r(id: u64) -> Param {
    Param::Ref(id)
}
fn f(x: f64) -> Param {
    Param::Real(x)
}
fn e(name: &str) -> Param {
    Param::Enum(name.into())
}
fn list(v: Vec<Param>) -> Param {
    Param::List(v)
}
fn reals(v: &[f64]) -> Param {
    list(v.iter().map(|x| f(*x)).collect())
}
fn ints(v: &[usize]) -> Param {
    list(v.iter().map(|x| Param::Int(*x as i64)).collect())
}
fn logical(l: Logical) -> Param {
    e(match l {
        Logical::True => "T",
        Logical::False => "F",
        Logical::Unknown => "U",
    })
}
fn boolean(b: bool) -> Param {
    e(if b { "T" } else { "F" })
}

fn curve_form(f: CurveForm) -> Param {
    e(match f {
        CurveForm::PolylineForm => "POLYLINE_FORM",
        CurveForm::CircularArc => "CIRCULAR_ARC",
        CurveForm::EllipticArc => "ELLIPTIC_ARC",
        CurveForm::ParabolicArc => "PARABOLIC_ARC",
        CurveForm::HyperbolicArc => "HYPERBOLIC_ARC",
        CurveForm::Unspecified => "UNSPECIFIED",
    })
}

fn surface_form(f: SurfaceForm) -> Param {
    e(match f {
        SurfaceForm::PlaneSurf => "PLANE_SURF",
        SurfaceForm::CylindricalSurf => "CYLINDRICAL_SURF",
        SurfaceForm::ConicalSurf => "CONICAL_SURF",
        SurfaceForm::SphericalSurf => "SPHERICAL_SURF",
        SurfaceForm::ToroidalSurf => "TOROIDAL_SURF",
        SurfaceForm::SurfOfRevolution => "SURF_OF_REVOLUTION",
        SurfaceForm::RuledSurf => "RULED_SURF",
        SurfaceForm::GeneralisedCone => "GENERALISED_CONE",
        SurfaceForm::QuadricSurf => "QUADRIC_SURF",
        SurfaceForm::SurfOfLinearExtrusion => "SURF_OF_LINEAR_EXTRUSION",
        SurfaceForm::Unspecified => "UNSPECIFIED",
    })
}

fn knot_spec(k: KnotSpec) -> Param {
    e(match k {
        KnotSpec::UniformKnots => "UNIFORM_KNOTS",
        KnotSpec::QuasiUniformKnots => "QUASI_UNIFORM_KNOTS",
        KnotSpec::PiecewiseBezierKnots => "PIECEWISE_BEZIER_KNOTS",
        KnotSpec::Unspecified => "UNSPECIFIED",
    })
}

/// Writes geometry into a [`Writer`]. Lengths are written in millimetres, or in the unit of
/// [`GeomWriter::in_unit`], and angles in radians: the representation context the caller writes must
/// say so.
pub struct GeomWriter<'w> {
    pub w: &'w mut Writer,
    /// The millimetres in the unit lengths are written in.
    mm: f64,
    /// The 2D parameter-space context pcurves refer to, once written.
    pcurve_context: Option<u64>,
    /// The pcurves its edges are written with.
    written_pcurves: WrittenPcurves,
    /// How many surfaces [`GeomWriter::surface`] has written, found again or not.
    #[cfg(test)]
    pub(crate) surfaces_written: usize,
}

impl<'w> GeomWriter<'w> {
    pub fn new(w: &'w mut Writer) -> Self {
        Self::in_unit(w, LengthUnit::Millimetre)
    }

    /// A writer of lengths in `unit`; the geometry it is given is in millimetres. The parameters
    /// along a curve and the angles stay as they are. A curve in a surface's (u, v) is written as
    /// given: where u or v is a length ([`uv_lengths`]) the caller divides it by the unit
    /// ([`topology`] does).
    pub fn in_unit(w: &'w mut Writer, unit: LengthUnit) -> Self {
        GeomWriter {
            w,
            mm: unit.mm(),
            pcurve_context: None,
            written_pcurves: WrittenPcurves::default(),
            #[cfg(test)]
            surfaces_written: 0,
        }
    }

    /// The millimetres in the unit lengths are written in.
    pub(crate) fn mm(&self) -> f64 {
        self.mm
    }

    /// The length `x` mm in the unit written, in 3D; a number of a 2D parameter space as it is.
    fn len(&self, x: f64, dim: usize) -> f64 {
        if dim == 2 { x } else { x / self.mm }
    }

    /// [`GeomWriter::len`] as a parameter.
    fn flen(&self, x: f64, dim: usize) -> Param {
        f(self.len(x, dim))
    }

    /// The edges of the B-reps written through it carry `written` ([`topology::brep`]).
    pub fn with_pcurves(mut self, written: WrittenPcurves) -> Self {
        self.written_pcurves = written;
        self
    }

    pub fn point(&mut self, p: P3) -> u64 {
        self.point_in(p, 3)
    }

    fn point_in(&mut self, p: P3, dim: usize) -> u64 {
        let p = p.map(|x| self.len(x, dim));
        self.w.add_coords("CARTESIAN_POINT", p.get(..dim).unwrap_or(&p))
    }

    fn direction_in(&mut self, d: P3, dim: usize) -> u64 {
        self.w.add_coords("DIRECTION", d.get(..dim).unwrap_or(&d))
    }

    pub fn direction(&mut self, d: P3) -> u64 {
        self.direction_in(d, 3)
    }

    fn vector_in(&mut self, d: P3, magnitude: f64, dim: usize) -> u64 {
        let d = self.direction_in(d, dim);
        let magnitude = self.flen(magnitude, dim);
        self.w.add("VECTOR", &[s(), r(d), magnitude])
    }

    fn placement_in(&mut self, p: &Placement, dim: usize) -> u64 {
        let o = self.point_in(p.origin, dim);
        let x = self.direction_in(p.ref_direction, dim);
        if dim == 2 {
            self.w.add("AXIS2_PLACEMENT_2D", &[s(), r(o), r(x)])
        } else {
            let z = self.direction_in(p.axis, dim);
            self.w.add("AXIS2_PLACEMENT_3D", &[s(), r(o), r(z), r(x)])
        }
    }

    pub fn placement(&mut self, p: &Placement) -> u64 {
        self.placement_in(p, 3)
    }

    pub fn axis1(&mut self, a: &Axis1) -> u64 {
        let o = self.point(a.origin);
        let d = self.direction(a.direction);
        self.w.add("AXIS1_PLACEMENT", &[s(), r(o), r(d)])
    }

    /// A 3D curve.
    pub fn curve(&mut self, c: &Curve) -> u64 {
        self.curve_in(c, 3)
    }

    /// A 3D curve whose own entity has a name; the entities it refers to have none.
    pub fn named_curve(&mut self, name: &str, c: &Curve) -> u64 {
        self.named_curve_in(name, c, 3)
    }

    fn curve_in(&mut self, c: &Curve, dim: usize) -> u64 {
        self.named_curve_in("", c, dim)
    }

    fn named_curve_in(&mut self, name: &str, c: &Curve, dim: usize) -> u64 {
        let n = || Param::Str(name.to_string());
        match c {
            Curve::Line { origin, direction, magnitude } => {
                let p = self.point_in(*origin, dim);
                let v = self.vector_in(*direction, *magnitude, dim);
                self.w.add("LINE", &[n(), r(p), r(v)])
            }
            Curve::Circle { position, radius } => {
                let p = self.placement_in(position, dim);
                let radius = self.flen(*radius, dim);
                self.w.add("CIRCLE", &[n(), r(p), radius])
            }
            Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => {
                let p = self.placement_in(position, dim);
                let (semi_axis_1, semi_axis_2) = (self.flen(*semi_axis_1, dim), self.flen(*semi_axis_2, dim));
                self.w.add("ELLIPSE", &[n(), r(p), semi_axis_1, semi_axis_2])
            }
            Curve::Hyperbola { position, semi_axis, semi_imag_axis } => {
                let p = self.placement_in(position, dim);
                let (semi_axis, semi_imag_axis) = (self.flen(*semi_axis, dim), self.flen(*semi_imag_axis, dim));
                self.w.add("HYPERBOLA", &[n(), r(p), semi_axis, semi_imag_axis])
            }
            Curve::Parabola { position, focal_dist } => {
                let p = self.placement_in(position, dim);
                let focal_dist = self.flen(*focal_dist, dim);
                self.w.add("PARABOLA", &[n(), r(p), focal_dist])
            }
            Curve::BSpline(b) => self.bspline_curve(name, b, dim),
            Curve::Polyline(pts) => {
                let ids = pts.iter().map(|p| r(self.point_in(*p, dim))).collect();
                self.w.add("POLYLINE", &[n(), list(ids)])
            }
            Curve::Trimmed { basis, trim_1, trim_2, sense, preference } => {
                let b = self.curve_in(basis, dim);
                let t1 = self.trims(trim_1, dim);
                let t2 = self.trims(trim_2, dim);
                let pref = e(match preference {
                    TrimPreference::Cartesian => "CARTESIAN",
                    TrimPreference::Parameter => "PARAMETER",
                    TrimPreference::Unspecified => "UNSPECIFIED",
                });
                self.w.add("TRIMMED_CURVE", &[n(), r(b), t1, t2, boolean(*sense), pref])
            }
            Curve::SurfaceCurve { kind, curve_3d, associated, master } => {
                let c3 = self.curve_in(curve_3d, 3);
                let items = associated
                    .iter()
                    .map(|a| match a {
                        Associated::Pcurve(pc) => {
                            let surface = self.surface(&pc.surface);
                            r(self.pcurve(surface, &pc.curve))
                        }
                        Associated::Surface(sf) => r(self.surface(sf)),
                    })
                    .collect();
                self.surface_curve(name, *kind, c3, items, *master)
            }
            Curve::Replica { parent, transform } => {
                let c = self.curve_in(parent, 3);
                let (x, y, z) = (self.direction(transform.x), self.direction(transform.y), self.direction(transform.z));
                let o = self.point(transform.origin);
                let t = self.w.add("CARTESIAN_TRANSFORMATION_OPERATOR_3D", &[s(), s(), r(x), r(y), r(o), f(transform.scale), r(z)]);
                self.w.add("CURVE_REPLICA", &[n(), r(c), r(t)])
            }
            Curve::OffsetCurve3d { basis, distance, self_intersect, ref_direction } => {
                let b = self.curve_in(basis, 3);
                let d = self.direction(*ref_direction);
                let distance = self.flen(*distance, 3);
                self.w.add("OFFSET_CURVE_3D", &[n(), r(b), distance, logical(*self_intersect), r(d)])
            }
        }
    }

    /// `curve`, in the (u, v) of `surface`, an entity written already.
    fn pcurve(&mut self, surface: u64, curve: &Curve) -> u64 {
        let c2 = self.curve_in(curve, 2);
        let ctx = self.pcurve_context();
        let rep = self.w.add("DEFINITIONAL_REPRESENTATION", &[s(), list(vec![r(c2)]), r(ctx)]);
        self.w.add("PCURVE", &[s(), r(surface), r(rep)])
    }

    /// The curve on surfaces made of entities written already: the 3D curve and what is
    /// associated with it.
    fn surface_curve(&mut self, name: &str, kind: SurfaceCurveKind, curve_3d: u64, associated: Vec<Param>, master: PreferredRep) -> u64 {
        let entity = match kind {
            SurfaceCurveKind::Surface => "SURFACE_CURVE",
            SurfaceCurveKind::Seam => "SEAM_CURVE",
            SurfaceCurveKind::Intersection => "INTERSECTION_CURVE",
            SurfaceCurveKind::BoundedSurface => "BOUNDED_SURFACE_CURVE",
        };
        let m = e(match master {
            PreferredRep::Curve3d => "CURVE_3D",
            PreferredRep::PcurveS1 => "PCURVE_S1",
            PreferredRep::PcurveS2 => "PCURVE_S2",
        });
        self.w.add(entity, &[Param::Str(name.to_string()), r(curve_3d), list(associated), m])
    }

    fn pcurve_context(&mut self) -> u64 {
        if let Some(c) = self.pcurve_context {
            return c;
        }
        let c = self.w.add_complex(&[
            ("GEOMETRIC_REPRESENTATION_CONTEXT", vec![Param::Int(2)]),
            ("PARAMETRIC_REPRESENTATION_CONTEXT", vec![]),
            ("REPRESENTATION_CONTEXT", vec![Param::Str("2D SPACE".into()), s()]),
        ]);
        self.pcurve_context = Some(c);
        c
    }

    fn trims(&mut self, t: &[Trim], dim: usize) -> Param {
        list(
            t.iter()
                .map(|t| match t {
                    Trim::Point(p) => r(self.point_in(*p, dim)),
                    Trim::Parameter(x) => Param::Typed("PARAMETER_VALUE".into(), vec![f(*x)]),
                })
                .collect(),
        )
    }

    fn bspline_curve(&mut self, name: &str, b: &BSplineCurve, dim: usize) -> u64 {
        let ctrl = list(b.points.iter().map(|p| r(self.point_in(*p, dim))).collect());
        let common = vec![Param::Int(b.degree as i64), ctrl, curve_form(b.form), logical(b.closed), logical(b.self_intersect)];
        let knots = vec![ints(&b.multiplicities), reals(&b.knots), knot_spec(b.knot_spec)];
        match &b.weights {
            None => {
                let mut p = vec![Param::Str(name.to_string())];
                p.extend(common);
                p.extend(knots);
                self.w.add("B_SPLINE_CURVE_WITH_KNOTS", &p)
            }
            Some(w) => self.w.add_complex(&[
                ("BOUNDED_CURVE", vec![]),
                ("B_SPLINE_CURVE", common),
                ("B_SPLINE_CURVE_WITH_KNOTS", knots),
                ("CURVE", vec![]),
                ("GEOMETRIC_REPRESENTATION_ITEM", vec![]),
                ("RATIONAL_B_SPLINE_CURVE", vec![reals(w)]),
                ("REPRESENTATION_ITEM", vec![Param::Str(name.to_string())]),
            ]),
        }
    }

    /// A surface.
    pub fn surface(&mut self, sf: &Surface) -> u64 {
        #[cfg(test)]
        {
            self.surfaces_written += 1;
        }
        match sf {
            Surface::Plane { position } => {
                let p = self.placement(position);
                self.w.add("PLANE", &[s(), r(p)])
            }
            Surface::Cylinder { position, radius } => {
                let p = self.placement(position);
                let radius = self.flen(*radius, 3);
                self.w.add("CYLINDRICAL_SURFACE", &[s(), r(p), radius])
            }
            Surface::Cone { position, radius, semi_angle } => {
                let p = self.placement(position);
                let radius = self.flen(*radius, 3);
                self.w.add("CONICAL_SURFACE", &[s(), r(p), radius, f(*semi_angle)])
            }
            Surface::Sphere { position, radius } => {
                let p = self.placement(position);
                let radius = self.flen(*radius, 3);
                self.w.add("SPHERICAL_SURFACE", &[s(), r(p), radius])
            }
            Surface::Torus { position, major_radius, minor_radius } => {
                let p = self.placement(position);
                let (major_radius, minor_radius) = (self.flen(*major_radius, 3), self.flen(*minor_radius, 3));
                self.w.add("TOROIDAL_SURFACE", &[s(), r(p), major_radius, minor_radius])
            }
            Surface::DegenerateTorus { position, major_radius, minor_radius, select_outer } => {
                let p = self.placement(position);
                let (major_radius, minor_radius) = (self.flen(*major_radius, 3), self.flen(*minor_radius, 3));
                self.w.add("DEGENERATE_TOROIDAL_SURFACE", &[s(), r(p), major_radius, minor_radius, boolean(*select_outer)])
            }
            Surface::BSpline(b) => self.bspline_surface(b),
            Surface::Revolution { profile, axis } => {
                let c = self.curve(profile);
                let a = self.axis1(axis);
                self.w.add("SURFACE_OF_REVOLUTION", &[s(), r(c), r(a)])
            }
            Surface::Extrusion { profile, direction, magnitude } => {
                let c = self.curve(profile);
                let v = self.vector_in(*direction, *magnitude, 3);
                self.w.add("SURFACE_OF_LINEAR_EXTRUSION", &[s(), r(c), r(v)])
            }
            Surface::Offset { basis, distance, self_intersect } => {
                let b = self.surface(basis);
                let distance = self.flen(*distance, 3);
                self.w.add("OFFSET_SURFACE", &[s(), r(b), distance, logical(*self_intersect)])
            }
            Surface::RectangularTrimmed { basis, u1, u2, v1, v2, u_sense, v_sense } => {
                let b = self.surface(basis);
                let [u, v] = uv_lengths(basis).map(|length| if length { self.mm } else { 1.0 });
                self.w.add(
                    "RECTANGULAR_TRIMMED_SURFACE",
                    &[s(), r(b), f(*u1 / u), f(*u2 / u), f(*v1 / v), f(*v2 / v), boolean(*u_sense), boolean(*v_sense)],
                )
            }
        }
    }

    fn bspline_surface(&mut self, b: &BSplineSurface) -> u64 {
        let ctrl = list(b.points.iter().map(|row| list(row.iter().map(|p| r(self.point(*p))).collect())).collect());
        let common = vec![
            Param::Int(b.u_degree as i64),
            Param::Int(b.v_degree as i64),
            ctrl,
            surface_form(b.form),
            logical(b.u_closed),
            logical(b.v_closed),
            logical(b.self_intersect),
        ];
        let knots = vec![ints(&b.u_multiplicities), ints(&b.v_multiplicities), reals(&b.u_knots), reals(&b.v_knots), knot_spec(b.knot_spec)];
        match &b.weights {
            None => {
                let mut p = vec![s()];
                p.extend(common);
                p.extend(knots);
                self.w.add("B_SPLINE_SURFACE_WITH_KNOTS", &p)
            }
            Some(w) => self.w.add_complex(&[
                ("BOUNDED_SURFACE", vec![]),
                ("B_SPLINE_SURFACE", common),
                ("B_SPLINE_SURFACE_WITH_KNOTS", knots),
                ("GEOMETRIC_REPRESENTATION_ITEM", vec![]),
                ("RATIONAL_B_SPLINE_SURFACE", vec![list(w.iter().map(|row| reals(row)).collect())]),
                ("REPRESENTATION_ITEM", vec![s()]),
                ("SURFACE", vec![]),
            ]),
        }
    }
}

/// Whether the surface's u and v are lengths, so they are numbers of the file's length unit: both
/// of a plane, v of a cylinder and of a cone (ISO 10303-42). Every other parameter is an angle, a
/// knot value or the parameter of a curve, whose own size carries the unit.
pub fn uv_lengths(sf: &Surface) -> [bool; 2] {
    match sf {
        Surface::Plane { .. } => [true, true],
        Surface::Cylinder { .. } | Surface::Cone { .. } => [false, true],
        Surface::Offset { basis, .. } | Surface::RectangularTrimmed { basis, .. } => uv_lengths(basis),
        Surface::Sphere { .. }
        | Surface::Torus { .. }
        | Surface::DegenerateTorus { .. }
        | Surface::BSpline(_)
        | Surface::Revolution { .. }
        | Surface::Extrusion { .. } => [false, false],
    }
}

#[cfg(test)]
mod writer_tests;

#[cfg(test)]
mod real_tests {
    use super::{real, real_into};

    /// The exact text each value must keep: Part 21's form of the shortest round-tripping decimal
    /// (`{x:?}`), with a decimal point in the mantissa and the exponent written `E`. Pinned from
    /// the writer's behaviour before [`real_into`] replaced the allocating form, so the change
    /// cannot move a byte of a file.
    #[test]
    fn the_text_of_a_real_is_unchanged() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (-1.0, "-1.0"),
            (0.5, "0.5"),
            (0.1, "0.1"),
            (1.0 / 3.0, "0.3333333333333333"),
            (100.0, "100.0"),
            (1e15, "1000000000000000.0"),
            (1e16, "1.E16"),
            (1e17, "1.E17"),
            (1e-5, "1.E-5"),
            (1e-6, "1.E-6"),
            (1e-7, "1.E-7"),
            (1.5e-7, "1.5E-7"),
            (1.25e-7, "1.25E-7"),
            (-1e-7, "-1.E-7"),
            (2.5e20, "2.5E20"),
            (-2.5e20, "-2.5E20"),
            (3.0e100, "3.E100"),
            (1e308, "1.E308"),
            (f64::MAX, "1.7976931348623157E308"),
            (f64::MIN_POSITIVE, "2.2250738585072014E-308"),
            (5e-324, "5.E-324"),
            (f64::EPSILON, "2.220446049250313E-16"),
            (123456789012345678.0, "1.2345678901234568E17"),
            // Part 21 has no form for these: they are written as `0.`, counted by the writer.
            (f64::NAN, "0."),
            (f64::INFINITY, "0."),
            (f64::NEG_INFINITY, "0."),
        ];
        for &(x, want) in cases {
            assert_eq!(real(x), want, "real({:?})", x.to_bits());
            let mut into = String::new();
            real_into(x, &mut into);
            assert_eq!(into, want, "real_into({:?})", x.to_bits());
        }
    }

    /// Every finite `f64`'s shortest form fits the stack buffer, so the allocating fallback of
    /// [`real_into`] is never taken and the text stays exact for the whole domain.
    #[test]
    fn a_finite_reals_text_fits_the_stack_buffer() {
        let longest = [f64::MAX, f64::MIN, f64::MIN_POSITIVE, 5e-324, -f64::MAX, -1.7976931348623157e308, -0.30000000000000004, 9007199254740993.0];
        for x in longest {
            assert!(format!("{x:?}").len() < super::REAL_MAX, "{x:?} is longer than REAL_MAX");
        }
    }
}
