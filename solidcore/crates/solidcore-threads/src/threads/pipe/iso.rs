//! The ISO pipe threads: G (ISO 228-1:2000, parallel, joints not pressure-tight on the threads) and R, Rc and Rp
//! (ISO 7-1:1994, joints pressure-tight on the threads), in millimetres.
//!
//! Both standards convert inch dimensions by one recipe, stated under ISO 7-1's table 1 ("converted into
//! millimetres on the basis of 1 inch = 25,4 mm, beginning with the number of threads per inch, which determines the
//! pitch P, the formula h = 0,640 327 P and the major diameter at the gauge plane. Pitch diameter and minor
//! diameter were then compiled by subtracting once or twice respectively the height of thread h"): P = 25.4/n and
//! h = 0.640327 P to 0.001 mm, the major diameter from an inch value to 0.001 mm, d2 = d - h and d1 = d - 2h with
//! the rounded h. A tie is rounded half up (`rule_isopipe.py`, RULES.md `isopipe_iso7_table1` and
//! `isopipe_iso228_table1`; 285 and 264 cells of 285 and 264 reproduced).
//!
//! - G: [`g_limits`] gives the limits of the internal thread and of the external classes A and B.
//! - R and Rc are taper threads: [`taper`] gives the gauge diameters, the gauge length and its limits (R), the
//!   tolerances in turns of thread (the standard's mandatory figures) and in millimetres (informative, rounded
//!   to 0.1 mm), the fitting allowance and the useful thread lengths.
//! - Rp: [`rp_limits`] gives the pitch and minor diameter limits, the gauge diameters plus and minus the
//!   diametral tolerance (T2/2 turns x P/16).

use super::{exact, float, Class, ClassLimits, Series, Size, Unit, ARITH};
use crate::threads::num::{q, Ratio, Tie, Q};
use crate::threads::types::{KeptAsPrinted, Limits, Side};
use crate::threads::ThreadFailure;
use crate::SolidError;

const OP: &str = "threads::pipe::iso";

fn arith() -> SolidError {
    SolidError::new(OP, ARITH)
}

// ---------------------------------------------------------------------------------------------------------------
// The thread form
// ---------------------------------------------------------------------------------------------------------------

/// 1 inch = 25,4 mm (ISO 7-1, note under table 1; `rule_isopipe.INCH`), in tenths of a millimetre.
const INCH_TENTHS_MM: i128 = 254;
/// h = 0,640 327 P (ISO 7-1 note under table 1, ISO 228-1 clause 4; `rule_isopipe.H_FACTOR`), in millionths.
pub const H_FACTOR_MILLIONTHS: i128 = 640_327;
/// The amount of taper, 1/16 on the diameter (ISO 7-1 table 1 footnote 1; `rule_isopipe.TAPER`).
pub const TAPER_DENOMINATOR: i128 = 16;

// ---------------------------------------------------------------------------------------------------------------
// The series
// ---------------------------------------------------------------------------------------------------------------

/// The nominal sizes of G, in sixteenths of an inch: 1/16 to 6 (ISO 228-1:2000 table 1; RULES.md `series_g`, "no
/// rule: a true input. Pipe nominal sizes are a list").
pub const G_SIZES: [u32; 24] = [
    1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 32, 36, 40, 44, 48, 56, 64, 72, 80, 88, 96,
];

/// The sizes of G that ISO 7-1 does not have (sixteenths): 5/8, 7/8, 1 1/8, 1 3/4, 2 1/4, 2 3/4, 3 1/2, 4 1/2 and
/// 5 1/2. R, Rc and Rp have the other 15 (ISO 7-1:1994 table 1; RULES.md `series_r`, "The G rule of this module
/// less the nominal sizes 5/8, 7/8, 1 1/8, 1 3/4, 2 1/4, 2 3/4, 3 1/2, 4 1/2 and 5 1/2").
pub const NOT_IN_ISO_7: [u32; 9] = [10, 14, 18, 28, 36, 44, 56, 72, 88];

/// Threads per inch as a step function of the size: (first size in sixteenths, threads per inch): 28 up to 1/8,
/// 19 from 1/4, 14 from 1/2, 11 from 1 (ISO 7-1 table 1 column 2, ISO 228-1 table 1; `rule_isopipe.TPI_STEPS`).
pub const TPI_STEPS: [(u32, u32); 4] = [(0, 28), (4, 19), (8, 14), (16, 11)];

/// The major diameter at the gauge plane (ISO 7-1) and the basic major diameter (ISO 228-1) as an inch value to
/// 0.001 in, the British pipe outside diameters (`rule_isopipe.MAJOR_STORED`; RULES.md: "Major diameter d = the
/// stored inch value x 25.4 rounded to 0.001"; 23 of 24 sizes round-trip). (sixteenths, thousandths of an inch.)
pub const MAJOR_INCH_THOUSANDTHS: [(u32, i128); 14] = [
    (2, 383),
    (4, 518),
    (6, 656),
    (8, 825),
    (10, 902),
    (12, 1041),
    (14, 1189),
    (16, 1309),
    (18, 1492),
    (20, 1650),
    (24, 1882),
    (28, 2116),
    (32, 2347),
    (36, 2587),
];

/// The major diameter of size 1/16 in micrometres: 7,723 mm, stored in millimetres because no inch value to 3 or 4
/// decimals gives it (`rule_isopipe.MAJOR_STORED["1/16"]`).
pub const MAJOR_1_16_MICROMETRES: i128 = 7723;

/// From 2 1/2 in up the major diameter in inches is the nominal size plus an offset: 0.460 in from 2 1/2 up to 3,
/// 0.450 in above 3 (`rule_isopipe.MAJOR_OFFSETS`, inferred from the numbers; it also gives the G sizes outside ISO
/// 228-1 above 3 in, RULES.md `isopipe_g_outside_iso228`). (first size in sixteenths, whether that size itself is
/// included, offset in thousandths of an inch.)
pub const MAJOR_OFFSETS: [(u32, bool, i128); 2] = [(40, true, 460), (48, false, 450)];

/// ISO 7-1 nominal gauge length of the external thread, in tenths of a millimetre, per size: no rule found, the
/// standard says only that it was "directly computed" (table 1 column 7; `rule_isopipe.GAUGE_LENGTH`).
pub const GAUGE_LENGTH_TENTHS_MM: [(u32, i128); 15] = [
    (1, 40),
    (2, 40),
    (4, 60),
    (6, 64),
    (8, 82),
    (12, 95),
    (16, 104),
    (20, 127),
    (24, 127),
    (32, 159),
    (40, 175),
    (48, 206),
    (64, 254),
    (80, 286),
    (96, 286),
];

/// ISO 7-1 tolerance T1/2 on the gauge length, in quarter turns of thread: 1 turn, 1 1/2 from 2 1/2 (table 1
/// column 9; `rule_isopipe.T1_TURNS`). (first size in sixteenths, quarter turns.)
pub const T1_QUARTER_TURNS: [(u32, u8); 2] = [(0, 4), (40, 6)];
/// ISO 7-1 tolerance T2/2 on the position of the gauge plane of the internal thread, in quarter turns: 1 1/4
/// turns, 1 1/2 from 2 1/2 (table 1 column 14; `rule_isopipe.T2_TURNS`).
pub const T2_QUARTER_TURNS: [(u32, u8); 2] = [(0, 5), (40, 6)];
/// ISO 7-1 fitting allowance, in quarter turns: 2 3/4 turns, 3 1/4 at 2, 4 from 2 1/2, 4 1/2 from 4, 5 from 5
/// (table 1 column 19; `rule_isopipe.ALLOW_TURNS`).
pub const ALLOWANCE_QUARTER_TURNS: [(u32, u8); 5] =
    [(0, 11), (32, 13), (40, 16), (64, 18), (80, 20)];

/// ISO 228-1 internal pitch diameter tolerance TD2 where the standard says it is not ISO 7-1's diametral
/// tolerance: "with the exception of those for thread sizes 1/16, 1/8, 1/4 and 3/8, for which slightly higher values
/// have been adopted" (ISO-228-1-2000-sample.txt line 196): 0,107 mm at 28 and 0,125 mm at 19 threads per inch
/// (table 1 column 9; `rule_isopipe.TD2_STORED`). (threads per inch, micrometres.)
pub const TD2_STATED_EXCEPTIONS_UM: [(u32, i128); 2] = [(28, 107), (19, 125)];

/// ISO 228-1 internal minor diameter tolerance TD1, one per pitch, no formula found (table 1 column 12;
/// `rule_isopipe.TD1`). (threads per inch, micrometres.)
pub const TD1_UM: [(u32, i128); 4] = [(28, 282), (19, 445), (14, 541), (11, 640)];

/// ISO 228-1 TD2 for 11 threads per inch above size 2 (2 1/4 to 6), as printed: 0,217 mm. The standard's own
/// sentence makes TD2 equal to ISO 7-1's diametral tolerance, which for these pitches and sizes is 1 1/2 turns x
/// P/16 = 0,216 mm (ISO 7-1 prints 0,216); the table prints 0,217 for all ten sizes and builds the class A and B
/// tolerances (0,217, 0,434) and the major diameter tolerance on it (ISO-228-1-2000-sample.txt lines 300 to 318;
/// `rule_isopipe.TD2_STORED["11 above 2"]`, RULES.md `isopipe_iso228_table1` caveat). Kept as printed.
pub const TD2_KEPT_AS_PRINTED: KeptAsPrinted = KeptAsPrinted {
    what: "ISO 228-1 internal pitch diameter tolerance TD2 of the sizes above 2 (11 threads per inch)",
    printed: "0,217",
    value: 0.217,
    construction: 0.216,
    why: "the table prints 0,217 for sizes 2 1/4 to 6 where its own sentence (TD2 = ISO 7-1's diametral tolerance, 1 1/2 turns x P/16) gives 0,216; \
          the class A and B and the major diameter tolerances are built on 0,217",
};
/// Above this size (sixteenths) G takes [`TD2_KEPT_AS_PRINTED`] (`rule_isopipe.TD2_STORED_THRESHOLD`, size 2).
pub const TD2_KEPT_ABOVE: u32 = 32;

// ---------------------------------------------------------------------------------------------------------------
// Turns of thread
// ---------------------------------------------------------------------------------------------------------------

/// A number of turns of thread, held in quarter turns (ISO 7-1's figures are 1, 1 1/4, 1 1/2, 2 3/4 and so on).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Turns(u8);

impl Turns {
    /// `n` quarter turns.
    pub const fn quarters(n: u8) -> Turns {
        Turns(n)
    }

    /// The number of quarter turns.
    pub const fn in_quarters(self) -> u8 {
        self.0
    }

    /// The number of turns.
    pub fn value(self) -> f64 {
        f64::from(self.0) / 4.0
    }

    fn ratio(self) -> Q {
        q(i128::from(self.0), 4)
    }

    /// As the standard writes it: `1`, `1 1/4`, `2 3/4`, `3/4`.
    pub fn label(self) -> String {
        let whole = self.0 / 4;
        let frac = match self.0 % 4 {
            1 => "1/4",
            2 => "1/2",
            3 => "3/4",
            _ => "",
        };
        match (whole, frac.is_empty()) {
            (w, true) => w.to_string(),
            (0, false) => frac.to_string(),
            (w, false) => format!("{w} {frac}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The construction
// ---------------------------------------------------------------------------------------------------------------

fn step<T: Copy>(steps: &[(u32, T)], size: Size) -> Option<T> {
    let mut out = None;
    for &(first, v) in steps {
        if size.in_sixteenths() >= first {
            out = Some(v);
        }
    }
    out
}

/// Whether the series (G, R, Rc or Rp) has the size.
pub fn has(series: Series, size: Size) -> bool {
    let n = size.in_sixteenths();
    match series {
        Series::G => G_SIZES.contains(&n),
        Series::R | Series::Rc | Series::Rp => G_SIZES.contains(&n) && !NOT_IN_ISO_7.contains(&n),
        _ => false,
    }
}

/// The sizes of an ISO series, smallest first (empty for another series).
pub fn sizes(series: Series) -> Vec<Size> {
    G_SIZES
        .iter()
        .map(|&n| Size::sixteenths(n))
        .filter(|&s| has(series, s))
        .collect()
}

/// The threads per inch of a size (by [`TPI_STEPS`]).
pub fn tpi(size: Size) -> u32 {
    step(&TPI_STEPS, size).unwrap_or(28)
}

/// The basic dimensions of an ISO pipe thread size, in millimetres: for R, Rc and Rp the diameters at the gauge
/// plane (ISO 7-1 table 1 columns 3 to 6), for G the basic diameters (ISO 228-1 table 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// Threads per inch.
    pub tpi: u32,
    /// The pitch as the tables print it, 25.4/n to 0.001 mm.
    pub pitch: f64,
    /// The exact pitch 25.4/n (the tolerances in millimetres are worked from it), as the nearest float.
    pub pitch_exact: f64,
    /// The height of thread h = 0.640327 P to 0.001 mm.
    pub height: f64,
    /// The major diameter d = D.
    pub major: f64,
    /// The pitch diameter d2 = D2 = d - h.
    pub pitch_diameter: f64,
    /// The minor diameter d1 = D1 = d - 2h.
    pub minor: f64,
}

/// The same, exact.
#[allow(clippy::struct_field_names)] // `pitch_exact` is the exact pitch, named as in [`Basic`]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Exact {
    pub(crate) tpi: u32,
    pub(crate) pitch_exact: Ratio,
    pub(crate) pitch: Ratio,
    pub(crate) height: Ratio,
    pub(crate) major: Ratio,
    pub(crate) pitch_diameter: Ratio,
    pub(crate) minor: Ratio,
}

fn major_inch(size: Size) -> Q {
    let n = size.in_sixteenths();
    if let Some(&(_, thou)) = MAJOR_INCH_THOUSANDTHS.iter().find(|(s, _)| *s == n) {
        return q(thou, 1000);
    }
    let mut out = Q(None);
    for &(first, inclusive, off) in &MAJOR_OFFSETS {
        if (inclusive && n >= first) || (!inclusive && n > first) {
            out = size.ratio() + q(off, 1000);
        }
    }
    out
}

pub(crate) fn exact_basic(size: Size) -> crate::Result<Exact> {
    if !G_SIZES.contains(&size.in_sixteenths()) {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "ISO pipe thread size",
            },
        ));
    }
    let n = tpi(size);
    let pitch_exact = exact((q(INCH_TENTHS_MM, 10) / q(i128::from(n), 1)).get())?;
    let pitch = exact(pitch_exact.round(3, Tie::Up))?;
    let height = exact(
        (q(H_FACTOR_MILLIONTHS, 1_000_000) * pitch_exact)
            .round(3, Tie::Up)
            .get(),
    )?;
    let major = if size.in_sixteenths() == 1 {
        exact(Ratio::new(MAJOR_1_16_MICROMETRES, 1000))?
    } else {
        exact(
            (major_inch(size) * q(INCH_TENTHS_MM, 10))
                .round(3, Tie::Up)
                .get(),
        )?
    };
    let pitch_diameter = exact((major - height).round(3, Tie::Up).get())?;
    let minor = exact((major - q(2, 1) * height).round(3, Tie::Up).get())?;
    Ok(Exact {
        tpi: n,
        pitch_exact,
        pitch,
        height,
        major,
        pitch_diameter,
        minor,
    })
}

/// The basic dimensions of a size of G (and of R, Rc, Rp, whose sizes are G's). `NotFound` for another size.
pub fn basic(size: Size) -> crate::Result<Basic> {
    let e = exact_basic(size)?;
    Ok(Basic {
        tpi: e.tpi,
        pitch: float(Some(e.pitch))?,
        pitch_exact: float(Some(e.pitch_exact))?,
        height: float(Some(e.height))?,
        major: float(Some(e.major))?,
        pitch_diameter: float(Some(e.pitch_diameter))?,
        minor: float(Some(e.minor))?,
    })
}

/// The ISO 228-1 tolerances of a G size, in millimetres (exact).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GTolerances {
    /// TD2, the upper deviation of the internal pitch diameter (lower 0).
    pub(crate) td2: Ratio,
    /// TD1, the upper deviation of the internal minor diameter (lower 0).
    pub(crate) td1: Ratio,
    /// Whether TD2 is [`TD2_KEPT_AS_PRINTED`].
    pub(crate) kept: bool,
}

pub(crate) fn g_tolerances(size: Size, b: &Exact) -> crate::Result<GTolerances> {
    let n = b.tpi;
    let td1 = TD1_UM
        .iter()
        .find(|(t, _)| *t == n)
        .map(|&(_, um)| um)
        .ok_or_else(arith)?;
    let td1 = exact(Ratio::new(td1, 1000))?;
    if n == 11 && size.in_sixteenths() > TD2_KEPT_ABOVE {
        return Ok(GTolerances {
            td2: exact(Ratio::new(217, 1000))?,
            td1,
            kept: true,
        });
    }
    if let Some(&(_, um)) = TD2_STATED_EXCEPTIONS_UM.iter().find(|(t, _)| *t == n) {
        return Ok(GTolerances {
            td2: exact(Ratio::new(um, 1000))?,
            td1,
            kept: false,
        });
    }
    // Stated: the internal pitch diameter tolerance is ISO 7-1's diametral tolerance, T2/2 turns x P x 1/16.
    let turns = step(&T2_QUARTER_TURNS, size).map(Turns).ok_or_else(arith)?;
    let td2 = exact(
        (turns.ratio() * b.pitch_exact / q(TAPER_DENOMINATOR, 1))
            .round(3, Tie::Up)
            .get(),
    )?;
    Ok(GTolerances {
        td2,
        td1,
        kept: false,
    })
}

/// The limits of size of G (ISO 228-1:2000 table 1) in a class: [`Class::Internal`] (the internal thread has one
/// class), [`Class::A`] or [`Class::B`] (external), in millimetres. The basic size is one limit of every diameter
/// and the tolerance gives the other (RULES.md `isopipe_limits_g`):
///
/// - internal: major from D (no upper limit in the table), pitch from D2 to D2 + TD2, minor from D1 to D1 + TD1;
/// - external: major from d - 2 TD2 to d, pitch from d2 - TD2 (class A) or d2 - 2 TD2 (class B) to d2, minor up to
///   d1 (no lower limit in the table).
///
/// `Invalid` where the limits would not make a thread ([`Limits::checked_as_thread`]; every size of the table
/// makes one, so this only guards the result).
pub fn g_limits(size: Size, class: Class) -> crate::Result<ClassLimits> {
    let b = exact_basic(size)?;
    let t = g_tolerances(size, &b)?;
    let kept = if t.kept {
        vec![TD2_KEPT_AS_PRINTED]
    } else {
        Vec::new()
    };
    let two = q(2, 1);
    let limits = match class {
        Class::Internal => Limits {
            major_max: None,
            major_min: Some(float(Some(b.major))?),
            pitch_max: Some(float((b.pitch_diameter + t.td2).get())?),
            pitch_min: Some(float(Some(b.pitch_diameter))?),
            minor_max: Some(float((b.minor + t.td1).get())?),
            minor_min: Some(float(Some(b.minor))?),
        },
        Class::A | Class::B => {
            let low = if class == Class::A {
                Q::from(t.td2)
            } else {
                two * t.td2
            };
            Limits {
                major_max: Some(float(Some(b.major))?),
                major_min: Some(float((b.major - two * t.td2).get())?),
                pitch_max: Some(float(Some(b.pitch_diameter))?),
                pitch_min: Some(float((b.pitch_diameter - low).get())?),
                minor_max: Some(float(Some(b.minor))?),
                minor_min: None,
            }
        }
        _ => {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of G (internal, A or B)",
                },
            ))
        }
    };
    Ok(ClassLimits {
        class,
        side: class.side(),
        unit: Unit::Millimetre,
        limits: limits.checked_as_thread()?,
        allowance: None,
        diametral_tolerance: None,
        kept_as_printed: kept,
    })
}

/// One row of ISO 7-1:1994 table 1, exact (`rule_isopipe.iso7`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Iso7 {
    pub(crate) basic: Exact,
    pub(crate) gauge: Ratio,
    pub(crate) t1: Turns,
    pub(crate) t1_mm: Ratio,
    pub(crate) gauge_max: Ratio,
    pub(crate) gauge_min: Ratio,
    pub(crate) t2: Turns,
    pub(crate) t2_mm: Ratio,
    pub(crate) allowance: Turns,
    pub(crate) allowance_mm: Ratio,
    pub(crate) useful: Ratio,
    pub(crate) useful_max: Ratio,
    pub(crate) useful_min: Ratio,
    pub(crate) across: Ratio,
}

pub(crate) fn iso7(size: Size) -> crate::Result<Iso7> {
    if !has(Series::R, size) {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "ISO 7-1 pipe thread size",
            },
        ));
    }
    let b = exact_basic(size)?;
    let n = size.in_sixteenths();
    let gauge = GAUGE_LENGTH_TENTHS_MM
        .iter()
        .find(|(s, _)| *s == n)
        .map(|&(_, g)| g)
        .ok_or_else(arith)?;
    let gauge = exact(Ratio::new(gauge, 10))?;
    // Footnote 2: the millimetres are the turns times the pitch, rounded to the nearest 0,1 mm (the exact pitch,
    // ties half up: 2 3/4 x 25.4/11 = 6.35 gives 6.4).
    let mm = |t: Turns| exact((t.ratio() * b.pitch_exact).round(1, Tie::Up).get());
    let t1 = step(&T1_QUARTER_TURNS, size).map(Turns).ok_or_else(arith)?;
    let t2 = step(&T2_QUARTER_TURNS, size).map(Turns).ok_or_else(arith)?;
    let allowance = step(&ALLOWANCE_QUARTER_TURNS, size)
        .map(Turns)
        .ok_or_else(arith)?;
    let (t1_mm, t2_mm, allowance_mm) = (mm(t1)?, mm(t2)?, mm(allowance)?);
    let gauge_max = exact((gauge + t1_mm).get())?;
    let gauge_min = exact((gauge - t1_mm).get())?;
    // Footnote 1: the diametral tolerance of Rp is T2/2 turns x the pitch x 1/16, to 0,001 mm.
    let across = exact(
        (t2.ratio() * b.pitch_exact / q(TAPER_DENOMINATOR, 1))
            .round(3, Tie::Up)
            .get(),
    )?;
    Ok(Iso7 {
        basic: b,
        gauge,
        t1,
        t1_mm,
        gauge_max,
        gauge_min,
        t2,
        t2_mm,
        allowance,
        allowance_mm,
        useful: exact((gauge + allowance_mm).get())?,
        useful_max: exact((gauge_max + allowance_mm).get())?,
        useful_min: exact((gauge_min + allowance_mm).get())?,
        across,
    })
}

/// The gauge length of R and its limits, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaugeLength {
    /// The nominal gauge length, the distance from the small end to the gauge plane.
    pub nominal: f64,
    /// The largest, nominal + T1/2.
    pub max: f64,
    /// The smallest, nominal - T1/2.
    pub min: f64,
}

/// The smallest length of useful external thread (R), for the nominal, largest and smallest gauge length: the gauge
/// length plus the fitting allowance, in millimetres.
#[allow(clippy::struct_field_names)] // each field is the length "at" one gauge length
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsefulThread {
    /// At the nominal gauge length.
    pub at_nominal: f64,
    /// At the largest gauge length.
    pub at_longest: f64,
    /// At the smallest gauge length.
    pub at_shortest: f64,
}

/// The tolerances of the taper threads R (external) and Rc (internal) of ISO 7-1:1994 table 1, which has no
/// classes and no limits of size: a taper thread is toleranced by where its gauge plane lies. Millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaperTolerance {
    /// External (R) or internal (Rc).
    pub side: Side,
    /// The diameters at the gauge plane.
    pub gauge_diameters: Basic,
    /// R: T1/2, the tolerance on the gauge length either way; Rc: T2/2, the tolerance on the position of the gauge
    /// plane either way. In turns of thread, the standard's mandatory figure.
    pub tolerance: Turns,
    /// The same in millimetres, informative: turns x 25.4/n, rounded half up to 0.1 mm.
    pub tolerance_mm: f64,
    /// R: the gauge length and its limits.
    pub gauge_length: Option<GaugeLength>,
    /// R: the fitting allowance in turns of thread.
    pub fitting_allowance: Option<Turns>,
    /// R: the fitting allowance in millimetres, informative.
    pub fitting_allowance_mm: Option<f64>,
    /// R: the smallest useful thread lengths.
    pub useful_thread_min: Option<UsefulThread>,
    /// Rc: how far the gauge plane lies behind the face of the internally threaded part, half a pitch (the exact
    /// pitch, millimetres).
    pub gauge_plane_behind_face: Option<f64>,
}

/// The tolerances of R or Rc of a size (see [`TaperTolerance`]). `NotFound` for another series or size.
pub fn taper(series: Series, size: Size) -> crate::Result<TaperTolerance> {
    let r = iso7(size)?;
    let gauge_diameters = basic(size)?;
    let f = |x: Ratio| float(Some(x));
    match series {
        Series::R => Ok(TaperTolerance {
            side: Side::External,
            gauge_diameters,
            tolerance: r.t1,
            tolerance_mm: f(r.t1_mm)?,
            gauge_length: Some(GaugeLength {
                nominal: f(r.gauge)?,
                max: f(r.gauge_max)?,
                min: f(r.gauge_min)?,
            }),
            fitting_allowance: Some(r.allowance),
            fitting_allowance_mm: Some(f(r.allowance_mm)?),
            useful_thread_min: Some(UsefulThread {
                at_nominal: f(r.useful)?,
                at_longest: f(r.useful_max)?,
                at_shortest: f(r.useful_min)?,
            }),
            gauge_plane_behind_face: None,
        }),
        Series::Rc => Ok(TaperTolerance {
            side: Side::Internal,
            gauge_diameters,
            tolerance: r.t2,
            tolerance_mm: f(r.t2_mm)?,
            gauge_length: None,
            fitting_allowance: None,
            fitting_allowance_mm: None,
            useful_thread_min: None,
            gauge_plane_behind_face: Some(gauge_diameters.pitch_exact / 2.0),
        }),
        _ => Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "taper ISO pipe thread (R or Rc)",
            },
        )),
    }
}

/// The limits of size of the parallel internal thread Rp of ISO 7-1: the gauge diameters as its basic size and the
/// diametral tolerance either way, applied to the pitch and minor diameters, in millimetres. ISO 7-1's table gives
/// the diametral tolerance only; that it applies to the pitch and minor diameters is the database's reading
/// (README "R, Rc, Rp"; ISO 2306 prints the same limits of the minor diameter). The table gives no limits for the
/// major diameter, which is `None` both ways. `Invalid` where the limits would not make a thread
/// ([`Limits::checked_as_thread`]; every size of the table makes one, so this only guards the result).
pub fn rp_limits(size: Size) -> crate::Result<ClassLimits> {
    let r = iso7(size)?;
    let (d2, d1, a) = (r.basic.pitch_diameter, r.basic.minor, r.across);
    Ok(ClassLimits {
        class: Class::Internal,
        side: Side::Internal,
        unit: Unit::Millimetre,
        limits: Limits {
            major_max: None,
            major_min: None,
            pitch_max: Some(float((d2 + a).get())?),
            pitch_min: Some(float((d2 - a).get())?),
            minor_max: Some(float((d1 + a).get())?),
            minor_min: Some(float((d1 - a).get())?),
        }
        .checked_as_thread()?,
        allowance: None,
        diametral_tolerance: Some(float(Some(a))?),
        kept_as_printed: Vec::new(),
    })
}

/// The tolerance T2/2 in turns of an ISO 7-1 size (Rc and Rp), `NotFound` for another size.
pub fn t2_turns(size: Size) -> crate::Result<Turns> {
    iso7(size).map(|r| r.t2)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn series_sizes() {
        assert_eq!(sizes(Series::G).len(), 24);
        assert_eq!(sizes(Series::R).len(), 15);
        assert_eq!(sizes(Series::Rp), sizes(Series::Rc));
        assert!(sizes(Series::Npt).is_empty());
        assert_eq!(Turns::quarters(11).label(), "2 3/4");
        assert_eq!(Turns::quarters(4).label(), "1");
        assert_eq!(Turns::quarters(3).label(), "3/4");
    }
}
