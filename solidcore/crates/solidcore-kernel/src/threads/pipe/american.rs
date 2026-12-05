//! The American pipe threads of *Handbook H28 (1957) Part II* (`downloads/h28/nbshandbook28supp1957pt2.txt`), in
//! inches: the taper threads NPT (section VII) and NPTF (dryseal, section VIII), and the straight threads NPSM,
//! NPSL, NPSC (section VII), NPSF and NPSI (dryseal, section VIII).
//!
//! Every thread hangs on the NPT basic dimensions of its size ([`npt_basic`], table VII.2), worked from three true
//! inputs per size: the pipe's outside diameter D, the threads per inch n and the hand-tight engagement L1
//! (RULES.md `uspipe_npt_basic`, 192 of 192 cells):
//!
//! - E0 = D - (0.05 D + 1.1)/n, the pitch diameter at the small end of the external thread (section VII par. 3);
//! - E1 = E0 + L1/16, the pitch diameter at the gauging notch, the end of the fitting;
//! - L2 = (0.8 D + 6.8)/n, the effective thread length, and E2 = E0 + L2/16 with the unrounded L2;
//! - E0, E1 and E2 to five places, L2 to four, a tie to the even digit (3 in: E0 = 3.340625 is printed 3.34062).
//!
//! One turn of the taper changes the diameter by 0.0625/n (table VII.2, "Increase in diameter per thread").
//!
//! - NPT and NPTF are taper threads: [`taper`] gives one turn of the gauge either way as a pitch diameter at the
//!   gauge plane, with the limits on thread height, truncation, flats, taper, lead and angle (tables VII.1, VII.3,
//!   VIII.1, VIII.2).
//! - The straight threads have limits of size, from E1 ([`straight_limits`]): NPSC E1 plus and minus 1 1/2 turns
//!   (table VII.4), NPSF E1 less 3/8 turn and 1 1/2 turns below (table VIII.7), NPSI E1 plus 5/8 turn and 1 1/2
//!   turns below (table VIII.8), NPSL and NPSM by the constructions of tables VII.7 and VII.6.
//!
//! Exact fractions throughout ([`Ratio`]); each value is rounded once to the places the handbook prints, a tie to
//! the even digit unless a rule says otherwise.

use super::{exact, float, Class, ClassLimits, Series, Size, Unit, ARITH};
use crate::math::det;
use crate::threads::num::{q, Decimal, Ratio, Rounding, Tie, Q};
use crate::threads::types::{checked_in_range, KeptAsPrinted, Limits, Side};
use crate::threads::ThreadFailure;
use crate::SolidError;

const OP: &str = "threads::pipe::american";

fn arith() -> SolidError {
    SolidError::new(OP, ARITH)
}

// ---------------------------------------------------------------------------------------------------------------
// The thread form
// ---------------------------------------------------------------------------------------------------------------

/// H = 0.866025 p, the height of the sharp V thread (section VII par. 2; `rule_uspipe.H_FACTOR`), millionths.
pub const H_MILLIONTHS: i128 = 866_025;
/// The basic taper, 3/4 in per foot on the pitch line, 1 in 16 on the diameter (section VII par. 2).
pub const TAPER_BASIC_IN_PER_FT: f64 = 0.75;

// ---------------------------------------------------------------------------------------------------------------
// The series
// ---------------------------------------------------------------------------------------------------------------

/// Table VII.2, per NPT size: the nominal size in sixteenths, the pipe outside diameter D and the hand-tight
/// engagement L1 in ten-thousandths of an inch (columns 2 and 6; `rule_uspipe.NPT_SIZES`). The sizes are a list
/// (RULES.md `series_npt`, "no rule: a true input"), D is a true input, and L1 has no rule (L1 x n runs 4.32, 4.36,
/// 4.10, 4.32, ... and is not monotone in D).
pub const NPT_SIZES: [(u32, i128, i128); 24] = [
    (1, 3125, 1600),
    (2, 4050, 1615),
    (4, 5400, 2278),
    (6, 6750, 2400),
    (8, 8400, 3200),
    (12, 10500, 3390),
    (16, 13150, 4000),
    (20, 16600, 4200),
    (24, 19000, 4200),
    (32, 23750, 4360),
    (40, 28750, 6820),
    (48, 35000, 7660),
    (56, 40000, 8210),
    (64, 45000, 8440),
    (80, 55630, 9370),
    (96, 66250, 9580),
    (128, 86250, 10630),
    (160, 107_500, 12100),
    (192, 127_500, 13600),
    (224, 140_000, 15620),
    (256, 160_000, 18120),
    (288, 180_000, 20000),
    (320, 200_000, 21250),
    (384, 240_000, 23750),
];

/// Threads per inch as a step function of the size, in half threads: 27 below 1/4, 18 from 1/4, 14 from 1/2, 11.5
/// from 1, 8 from 2 1/2 (RULES.md `series_npt`; table VII.2 column 3). (first size in sixteenths, half threads.)
pub const TPI_STEPS_HALVES: [(u32, u32); 5] = [(0, 54), (4, 36), (8, 28), (16, 23), (40, 16)];

/// The size ranges of the series, in sixteenths (first, last), each a run of the NPT sizes: NPT 1/16 to 24; NPTF
/// to 3 (table VIII.4 and RULES.md `series_nptf`); NPSM 1/8 to 6 (table VII.6, `series_npsm`); NPSL 1/8 to 12
/// (table VII.7, `series_npsl`); NPSC 1/8 to 4 (table VII.4: "Table VII.4 stops at 4 in", `uspipe_npsc`); NPSF and
/// NPSI 1/16 to 1 (tables VIII.7 and VIII.8, `uspipe_npsf`, `uspipe_npsi`).
pub const SERIES_RANGES: [(Series, u32, u32); 7] = [
    (Series::Npt, 1, 384),
    (Series::Nptf, 1, 48),
    (Series::Npsm, 2, 96),
    (Series::Npsl, 2, 192),
    (Series::Npsc, 2, 64),
    (Series::Npsf, 1, 16),
    (Series::Npsi, 1, 16),
];

// ---------------------------------------------------------------------------------------------------------------
// Truncation and the tolerances on taper, lead and angle
// ---------------------------------------------------------------------------------------------------------------

/// NPT (table VII.1): the largest truncation as a factor of the pitch, by threads per inch (half threads,
/// thousandths): 27: 0.096, 18: 0.088, 14: 0.078, 11.5: 0.073, 8: 0.062. They fit no law in p
/// (`rule_uspipe.NPT_TMAX`).
pub const NPT_LARGEST_TRUNCATION: [(u32, i128); 5] =
    [(54, 96), (36, 88), (28, 78), (23, 73), (16, 62)];
/// NPT: the smallest truncation, 0.033p ("truncated ... a minimum of 0.033p", section VII par. 2), thousandths.
pub const NPT_SMALLEST_TRUNCATION: i128 = 33;
/// NPT (table VII.3): the tolerance on the 60 degree angle, plus and minus, in tenths of a degree, by threads per
/// inch (half threads): 2.5, 2, 2, 1.5, 1.5 (`rule_uspipe.NPT_ANGLE`).
pub const NPT_ANGLE_TENTHS_DEG: [(u32, i128); 5] =
    [(54, 25), (36, 20), (28, 20), (23, 15), (16, 15)];
/// NPT (table VII.3): the taper on the pitch line, largest 7/8 and smallest 11/16 in per foot, and the lead
/// tolerance 0.003 in over the length of effective thread (`rule_uspipe.NPT_TAPER`, `NPT_LEAD`).
pub const NPT_TAPER_IN_PER_FT: (f64, f64) = (0.875, 0.6875);
/// See [`NPT_TAPER_IN_PER_FT`]: the NPT lead tolerance in ten-thousandths.
pub const NPT_LEAD_TEN_THOUSANDTHS: i128 = 30;
/// NPT (table VII.1): the largest thread height 0.8p, the smallest (0.866 - 2 x largest truncation factor) p (the
/// constant 0.866, not 0.866025: 0.866025 misses 14 threads per inch), the flat factor = truncation factor x
/// 2/1.732051 to three places (`rule_uspipe.npt_trunc`). The constants in millionths.
pub const NPT_FORM_MILLIONTHS: [i128; 3] = [800_000, 866_000, 1_732_051];

/// NPTF (table VIII.2): the smallest crest flat, by threads per inch (half threads, thousandths of an inch): 27:
/// 0.002, 18: 0.003, 14: 0.003, 11.5: 0.004, 8: 0.006 (the flats in round thousandths are primary;
/// `rule_uspipe.NPTF_CREST_FLAT_MIN`).
pub const NPTF_CREST_FLAT_MIN: [(u32, i128); 5] = [(54, 2), (36, 3), (28, 3), (23, 4), (16, 6)];
/// NPTF: the tolerance on the crest flat, 0.002 in (`rule_uspipe.NPTF_CREST_TOL`), thousandths.
pub const NPTF_CREST_FLAT_TOLERANCE: i128 = 2;
/// NPTF: the tolerance on the root flat (thousandths): 0.002, or 0.003 at 11.5 and 8 (`NPTF_ROOT_FLAT_TOL`).
pub const NPTF_ROOT_FLAT_TOLERANCE: [(u32, i128); 5] =
    [(54, 2), (36, 2), (28, 2), (23, 3), (16, 3)];
/// NPTF: the smallest thread height, no rule found (hundred-thousandths): 0.02426, 0.03856, 0.05236, 0.06313,
/// 0.09275 (`rule_uspipe.NPTF_HMIN`, read twice by `h28_pipe.py`).
pub const NPTF_HEIGHT_MIN: [(u32, i128); 5] =
    [(54, 2426), (36, 3856), (28, 5236), (23, 6313), (16, 9275)];
/// NPTF (table VIII.1): the lead tolerance (ten-thousandths): 0.0010, 0.0015, 0.0020, 0.0025, 0.0040
/// (`rule_uspipe.NPTF_LEAD`).
pub const NPTF_LEAD: [(u32, i128); 5] = [(54, 10), (36, 15), (28, 20), (23, 25), (16, 40)];
/// NPTF (table VIII.1): the tolerance on the 30 degree half angle (hundredths of a degree): 1, 1, 1, 0.75, 0.75
/// (`rule_uspipe.NPTF_ANGLE`).
pub const NPTF_ANGLE_HUNDREDTHS_DEG: [(u32, i128); 5] =
    [(54, 100), (36, 100), (28, 100), (23, 75), (16, 75)];
/// NPTF (table VIII.1): the taper, largest 13/16 and smallest 11/16 in per foot (`rule_uspipe.NPTF_TAPER`).
pub const NPTF_TAPER_IN_PER_FT: (f64, f64) = (0.8125, 0.6875);

/// NPTF 14 threads per inch, the largest thread height as table VIII.2 prints it, 0.05500 in. The rule (H less the
/// two smallest truncations, each factor to three places) gives 0.05493: the handbook took the root factor as 0.060
/// where 0.0043301 x 14 = 0.0606 gives 0.061 (`rule_uspipe.NPTF_HMAX_STORED`, RULES.md `uspipe_nptf_truncation`).
pub const NPTF_HEIGHT_MAX_KEPT: KeptAsPrinted = KeptAsPrinted {
    what: "NPTF 14 threads per inch: largest height of thread",
    printed: "0.05500",
    value: 0.055,
    construction: 0.05493,
    why: "table VIII.2 prints (0.866025 - 0.036 - 0.060)/14 = 0.05500, the root factor taken as 0.060 where 0.0043301 x 14 gives 0.061",
};

// ---------------------------------------------------------------------------------------------------------------
// Straight thread inputs and kept cells
// ---------------------------------------------------------------------------------------------------------------

/// NPSM (table VII.6): the class 2A and 2B pitch diameter tolerances (ten-thousandths) and the internal largest
/// minor diameter (thousandths), per size in sixteenths. No rule found: the Unified 2A formula gets at best 14 of 15
/// (`rule_uspipe.NPSM_IN`, RULES.md `uspipe_npsm`).
pub const NPSM_INPUTS: [(u32, i128, i128, i128); 15] = [
    (2, 36, 47, 364),
    (4, 44, 58, 481),
    (6, 45, 59, 612),
    (8, 51, 67, 759),
    (12, 53, 69, 970),
    (16, 58, 76, 1211),
    (20, 60, 78, 1555),
    (24, 61, 79, 1794),
    (32, 62, 81, 2268),
    (40, 74, 98, 2727),
    (48, 76, 99, 3353),
    (56, 77, 100, 3848),
    (64, 77, 100, 4346),
    (80, 79, 105, 5408),
    (96, 81, 105, 6464),
];

/// NPSL (table VII.7): the superseded hand-tight engagement L1 taken for 1/8-27 (0.1800 in) and 1/4-18 (0.2000 in)
/// (appendix 7 par. 9, stated for the dryseal threads: "superseded dimensions of L1 equals 0.1800 ... and 0.2000";
/// their use for NPSL is inferred from the fit; `rule_uspipe.L1_SUPERSEDED`). (sixteenths, ten-thousandths.)
pub const NPSL_L1_SUPERSEDED: [(u32, i128); 2] = [(2, 1800), (4, 2000)];

/// The NPSF largest pitch diameters that are not E1 less 3/8 turn, as table VIII.7 prints them (page image
/// `downloads/h28/pages-pdfjs/pt2-p35.png`; `rule_uspipe.NPSF_MAX_STORED`). (sixteenths, kept cell, whether the
/// printed smallest pitch diameter is built on the printed largest; for 1 in it follows the rule's 1.2366,
/// `NPSF_MAX_STORED_FEEDS_MIN`.)
pub const NPSF_MAX_KEPT: [(u32, KeptAsPrinted, bool); 3] = [
    (
        4,
        KeptAsPrinted {
            what: "1/4-18 NPSF: largest pitch diameter",
            printed: "0.4904",
            value: 0.4904,
            construction: 0.4903,
            why: "E1 - 3/8 turn = 0.49033, printed 0.4904 (page image pt2-p35); the smallest, 0.4852, is built on the printed value",
        },
        true,
    ),
    (
        8,
        KeptAsPrinted {
            what: "1/2-14 NPSF: largest pitch diameter",
            printed: "0.7767",
            value: 0.7767,
            construction: 0.7768,
            why: "E1 - 3/8 turn = 0.776755, printed 0.7767 (page image pt2-p35); the smallest, 0.7700, is built on the printed value",
        },
        true,
    ),
    (
        16,
        KeptAsPrinted {
            what: "1-11 1/2 NPSF: largest pitch diameter",
            printed: "1.2365",
            value: 1.2365,
            construction: 1.2366,
            why: "E1 - 3/8 turn = 1.236592, printed 1.2365 (page image pt2-p35); the printed smallest, 1.2284, comes from 1.2366, \
                  so 1.2365 is most likely a slip in the largest alone",
        },
        false,
    ),
];

// ---------------------------------------------------------------------------------------------------------------
// Sizes and threads per inch
// ---------------------------------------------------------------------------------------------------------------

fn npt_row(size: Size) -> Option<(i128, i128)> {
    NPT_SIZES
        .iter()
        .find(|(s, _, _)| *s == size.in_sixteenths())
        .map(|&(_, d, l1)| (d, l1))
}

/// The threads per inch of an NPT size in half threads (54 for 27, 23 for 11 1/2); `None` for a size NPT does not
/// have.
pub fn tpi_halves(size: Size) -> Option<u32> {
    npt_row(size)?;
    let mut out = None;
    for &(first, h) in &TPI_STEPS_HALVES {
        if size.in_sixteenths() >= first {
            out = Some(h);
        }
    }
    out
}

/// Threads per inch as the handbook writes them in a designation: `27`, `11 1/2`.
pub fn tpi_label(halves: u32) -> String {
    if halves % 2 == 1 {
        format!("{} 1/2", halves / 2)
    } else {
        (halves / 2).to_string()
    }
}

/// Whether an American series has the size.
pub fn has(series: Series, size: Size) -> bool {
    let n = size.in_sixteenths();
    npt_row(size).is_some()
        && SERIES_RANGES
            .iter()
            .any(|&(s, first, last)| s == series && (first..=last).contains(&n))
}

/// The sizes of an American series, smallest first (empty for another series).
pub fn sizes(series: Series) -> Vec<Size> {
    NPT_SIZES
        .iter()
        .map(|&(s, _, _)| Size::sixteenths(s))
        .filter(|&s| has(series, s))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Basic dimensions
// ---------------------------------------------------------------------------------------------------------------

/// The NPT basic dimensions of a size (table VII.2), inches. The rounded values are those the handbook prints;
/// the exact ones are what the straight pipe and hose coupling threads are built from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// The pipe's outside diameter D.
    pub outside_diameter: f64,
    /// Threads per inch.
    pub tpi: f64,
    /// The hand-tight engagement L1.
    pub l1: f64,
    /// E0, the pitch diameter at the small end of the external thread, to five places.
    pub e0: f64,
    /// E1, the pitch diameter at the gauging notch (the end of the internal thread), to five places.
    pub e1: f64,
    /// E2, the pitch diameter at the end of the effective thread, to five places.
    pub e2: f64,
    /// L2, the length of effective thread, to four places.
    pub l2: f64,
    /// The thread height h = 0.8p, unrounded.
    pub height: f64,
    /// E0 exact.
    pub e0_exact: Ratio,
    /// E1 exact.
    pub e1_exact: Ratio,
    /// E2 exact (from the unrounded L2).
    pub e2_exact: Ratio,
    /// L2 exact.
    pub l2_exact: Ratio,
}

/// The exact dimensions of a taper thread of any outside diameter D, threads per inch n and hand-tight engagement
/// L1, by the formulas of section VII (see the module doc).
fn exact_taper(d: Ratio, n: Ratio, l1: Ratio) -> Option<(Ratio, Ratio, Ratio, Ratio)> {
    let e0 = (d - (q(5, 100) * d + q(11, 10)) / n).get()?;
    let l2 = ((q(8, 10) * d + q(68, 10)) / n).get()?;
    let e1 = (e0 + l1 / q(16, 1)).get()?;
    let e2 = (e0 + l2 / q(16, 1)).get()?;
    Some((e0, e1, e2, l2))
}

fn basic_from(d: Ratio, n: Ratio, l1: Ratio) -> crate::Result<Basic> {
    let (e0, e1, e2, l2) = exact_taper(d, n, l1).ok_or_else(arith)?;
    let five = |x: Ratio| float(x.round(5, Tie::Even));
    Ok(Basic {
        outside_diameter: float(Some(d))?,
        tpi: float(Some(n))?,
        l1: float(Some(l1))?,
        e0: five(e0)?,
        e1: five(e1)?,
        e2: five(e2)?,
        l2: float(l2.round(4, Tie::Even))?,
        height: float((q(8, 10) / n).get())?,
        e0_exact: e0,
        e1_exact: e1,
        e2_exact: e2,
        l2_exact: l2,
    })
}

fn size_inputs(size: Size) -> crate::Result<(Ratio, Ratio, Ratio)> {
    let not_found = || SolidError::new(OP, ThreadFailure::NotFound { what: "NPT size" });
    let (d, l1) = npt_row(size).ok_or_else(not_found)?;
    let h = tpi_halves(size).ok_or_else(not_found)?;
    Ok((
        exact(Ratio::new(d, 10_000))?,
        exact(Ratio::new(i128::from(h), 2))?,
        exact(Ratio::new(l1, 10_000))?,
    ))
}

/// The NPT basic dimensions of a nominal size (table VII.2): E0, E1, E2 and L2 from the pipe's outside diameter,
/// the threads per inch and the hand-tight engagement. `NotFound` for a size NPT does not have.
///
/// The straight pipe threads NPSM, NPSL and NPSH have E1 as their basic pitch diameter, NPSC, NPSF and NPSI are
/// toleranced from it; [`Basic::e1_exact`] is the unrounded E1 they are built from.
pub fn npt_basic(size: Size) -> crate::Result<Basic> {
    let (d, n, l1) = size_inputs(size)?;
    basic_from(d, n, l1)
}

/// The basic dimensions of an American series' size: those of the NPT size (see [`npt_basic`]).
pub fn basic(series: Series, size: Size) -> crate::Result<Basic> {
    if !has(series, size) {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "size of this American pipe thread series",
            },
        ));
    }
    npt_basic(size)
}

/// The basic dimensions of a taper pipe thread of any outside diameter D (inches, above 0 up to 1000), threads per
/// inch n (above 0 up to 1000) and hand-tight engagement L1 (inches, above 0 up to 1000), by the formulas of table
/// VII.2. Each number is read as its shortest decimal text, as the rule module reads a stored number. `Invalid`
/// where E0 is not positive (the pitch too coarse for the pipe).
pub fn taper_basic(outside_diameter: f64, tpi: f64, l1: f64) -> crate::Result<Basic> {
    let d = checked_in_range("pipe outside diameter", outside_diameter, 0.0, 1000.0)?;
    let n = checked_in_range("threads per inch", tpi, 0.0, 1000.0)?;
    let l = checked_in_range("hand-tight engagement", l1, 0.0, 1000.0)?;
    let d = Ratio::from_f64_repr(d).ok_or_else(arith)?;
    let n = Ratio::from_f64_repr(n).ok_or_else(arith)?;
    let l = Ratio::from_f64_repr(l).ok_or_else(arith)?;
    let b = basic_from(d, n, l)?;
    if b.e0_exact <= Ratio::ZERO {
        return Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the pitch diameter at the small end is not positive",
            },
        ));
    }
    Ok(b)
}

/// One turn of the taper on the diameter, 0.0625/n (table VII.2), exact.
fn turn(n: Ratio) -> Q {
    q(1, 16) / n
}

// ---------------------------------------------------------------------------------------------------------------
// Taper threads
// ---------------------------------------------------------------------------------------------------------------

/// What an angle tolerance is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AngleOn {
    /// The 60 degree angle of the thread (NPT).
    Angle60,
    /// The 30 degree half angle of the thread (NPTF).
    HalfAngle30,
}

/// The limits on the form of a taper pipe thread by threads per inch, inches unless named: truncation (the radial
/// height cut from the sharp V at crest or root) and flat (the width that leaves), and the tolerances on taper,
/// lead and angle (NPT tables VII.1 and VII.3, NPTF tables VIII.1 and VIII.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FormLimits {
    /// Largest taper on the pitch line, inches per foot.
    pub taper_max: f64,
    /// Smallest taper on the pitch line, inches per foot.
    pub taper_min: f64,
    /// Largest thread height.
    pub thread_height_max: f64,
    /// Smallest thread height.
    pub thread_height_min: f64,
    /// Smallest truncation of the crest.
    pub crest_truncation_min: f64,
    /// Largest truncation of the crest.
    pub crest_truncation_max: f64,
    /// Smallest truncation of the root.
    pub root_truncation_min: f64,
    /// Largest truncation of the root.
    pub root_truncation_max: f64,
    /// Smallest flat at the crest.
    pub crest_flat_min: f64,
    /// Largest flat at the crest.
    pub crest_flat_max: f64,
    /// Smallest flat at the root.
    pub root_flat_min: f64,
    /// Largest flat at the root.
    pub root_flat_max: f64,
    /// The lead tolerance, plus and minus, over the length of effective thread.
    pub lead_tolerance: f64,
    /// The angle tolerance, plus and minus, in degrees.
    pub angle_tolerance_deg: f64,
    /// What the angle tolerance is on.
    pub angle_on: AngleOn,
    /// A value printed differently from the rule and kept as printed (NPTF 14 threads per inch).
    pub kept_as_printed: Option<KeptAsPrinted>,
}

fn by_tpi(table: &[(u32, i128)], halves: u32) -> crate::Result<i128> {
    table
        .iter()
        .find(|(h, _)| *h == halves)
        .map(|&(_, v)| v)
        .ok_or_else(|| {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "taper pipe threads per inch",
                },
            )
        })
}

fn f4(x: Q) -> crate::Result<f64> {
    float(x.round(4, Tie::Even).get())
}

fn f5(x: Q) -> crate::Result<f64> {
    float(x.round(5, Tie::Even).get())
}

/// The NPT form limits for a number of threads per inch in half threads (54, 36, 28, 23, 16), by the rule of
/// RULES.md `uspipe_npt_truncation` (55 of 55 cells): the largest thread height 0.8p and the smallest
/// (0.866 - 2f)p to five places, f the largest truncation factor; the truncations 0.033p and fp to four; each flat
/// its flat factor (the truncation factor x 2/1.732051, to three places) times p, to four. The crest and the root
/// take the same limits.
pub fn npt_form(tpi_halves: u32) -> crate::Result<FormLimits> {
    let fmax = q(by_tpi(&NPT_LARGEST_TRUNCATION, tpi_halves)?, 1000);
    let angle = by_tpi(&NPT_ANGLE_TENTHS_DEG, tpi_halves)?;
    let n = exact(Ratio::new(i128::from(tpi_halves), 2))?;
    let p = q(1, 1) / n;
    let fmin = q(NPT_SMALLEST_TRUNCATION, 1000);
    let [hmax_k, hmin_k, divisor] = NPT_FORM_MILLIONTHS;
    let div = q(divisor, 1_000_000);
    let wmin = (fmin * q(2, 1) / div).round(3, Tie::Even);
    let wmax = (fmax * q(2, 1) / div).round(3, Tie::Even);
    let tmin = f4(fmin * p)?;
    let tmax = f4(fmax * p)?;
    let flat_min = f4(wmin * p)?;
    let flat_max = f4(wmax * p)?;
    Ok(FormLimits {
        taper_max: NPT_TAPER_IN_PER_FT.0,
        taper_min: NPT_TAPER_IN_PER_FT.1,
        thread_height_max: f5(q(hmax_k, 1_000_000) * p)?,
        thread_height_min: f5((q(hmin_k, 1_000_000) - q(2, 1) * fmax) * p)?,
        crest_truncation_min: tmin,
        crest_truncation_max: tmax,
        root_truncation_min: tmin,
        root_truncation_max: tmax,
        crest_flat_min: flat_min,
        crest_flat_max: flat_max,
        root_flat_min: flat_min,
        root_flat_max: flat_max,
        lead_tolerance: float(Ratio::new(NPT_LEAD_TEN_THOUSANDTHS, 10_000))?,
        angle_tolerance_deg: float(Ratio::new(angle, 10))?,
        angle_on: AngleOn::Angle60,
        kept_as_printed: None,
    })
}

/// The NPTF form limits for a number of threads per inch in half threads, by the rule of RULES.md
/// `uspipe_nptf_truncation` (74 of 75 cells): the crest flat from its smallest value to 0.002 more, the root flat
/// from the largest crest flat to the root tolerance more, each truncation its flat x 0.866025 to four places, and
/// the largest thread height (0.866025 - crest factor - root factor) p to five places, each factor the smallest
/// truncation x n to three places. The smallest thread height, the lead and the half-angle tolerances are inputs;
/// the largest height of 14 threads per inch is kept as printed ([`NPTF_HEIGHT_MAX_KEPT`]).
pub fn nptf_form(tpi_halves: u32) -> crate::Result<FormLimits> {
    let cmin = q(by_tpi(&NPTF_CREST_FLAT_MIN, tpi_halves)?, 1000);
    let root_tol = q(by_tpi(&NPTF_ROOT_FLAT_TOLERANCE, tpi_halves)?, 1000);
    let hmin = by_tpi(&NPTF_HEIGHT_MIN, tpi_halves)?;
    let lead = by_tpi(&NPTF_LEAD, tpi_halves)?;
    let angle = by_tpi(&NPTF_ANGLE_HUNDREDTHS_DEG, tpi_halves)?;
    let n = exact(Ratio::new(i128::from(tpi_halves), 2))?;
    let p = q(1, 1) / n;
    let h = q(H_MILLIONTHS, 1_000_000);
    let cmax = cmin + q(NPTF_CREST_FLAT_TOLERANCE, 1000);
    let rmin = cmax;
    let rmax = rmin + root_tol;
    let factor = |w: Q| (w * h * n).round(3, Tie::Even);
    let rule_hmax = f5((h - factor(cmin) - factor(rmin)) * p)?;
    let (hmax, kept) = if tpi_halves == 28 {
        (NPTF_HEIGHT_MAX_KEPT.value, Some(NPTF_HEIGHT_MAX_KEPT))
    } else {
        (rule_hmax, None)
    };
    Ok(FormLimits {
        taper_max: NPTF_TAPER_IN_PER_FT.0,
        taper_min: NPTF_TAPER_IN_PER_FT.1,
        thread_height_max: hmax,
        thread_height_min: float(Ratio::new(hmin, 100_000))?,
        crest_truncation_min: f4(cmin * h)?,
        crest_truncation_max: f4(cmax * h)?,
        root_truncation_min: f4(rmin * h)?,
        root_truncation_max: f4(rmax * h)?,
        crest_flat_min: float(cmin.get())?,
        crest_flat_max: float(cmax.get())?,
        root_flat_min: float(rmin.get())?,
        root_flat_max: float(rmax.get())?,
        lead_tolerance: float(Ratio::new(lead, 10_000))?,
        angle_tolerance_deg: float(Ratio::new(angle, 100))?,
        angle_on: AngleOn::HalfAngle30,
        kept_as_printed: kept,
    })
}

/// Where the gauge of a taper pipe thread is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GaugePlane {
    /// The end of the pipe (basic pitch diameter E0): the face of the ring gauge is flush with it at basic size.
    EndOfPipe,
    /// The end of the fitting, or the bottom of its chamfer (basic pitch diameter E1): the notch of the plug gauge is
    /// flush with it at basic size.
    EndOfFitting,
}

/// The tolerance of an NPT or NPTF thread on one side (sections VII par. 8 and VIII par. 1: "The maximum allowable
/// variation in the commercial product is 1 turn large or 1 turn small" on the working gauge, the gauge's own error
/// allowed for). Inches.
///
/// The handbook gives no limits of size. [`pitch_max`](Self::pitch_max) and [`pitch_min`](Self::pitch_min) give
/// that turn as a diameter (0.0625/n) at the plane where the gauge is read, for a thread of basic taper, lead and
/// angle: an equivalent, not limits the handbook prints. The two sides of a size are not at the same plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaperTolerance {
    /// The side.
    pub side: Side,
    /// Where the gauge is read.
    pub gauged_at: GaugePlane,
    /// The turns of the gauge the product may stand large or small: 1.
    pub tolerance_turns: u8,
    /// The basic pitch diameter at that plane as table VII.2 prints it: E0 (external) or E1 (internal).
    pub pitch_basic: f64,
    /// The printed basic plus one turn, to five places (RULES.md `uspipe_npt_gauge_limits`: from the printed basic;
    /// from the unrounded one 104 cells miss).
    pub pitch_max: f64,
    /// The printed basic less one turn, to five places.
    pub pitch_min: f64,
    /// The basic taper, 0.75 in per foot.
    pub taper_basic_in_per_ft: f64,
    /// The limits on the thread's form.
    pub form: FormLimits,
}

/// The tolerance of NPT or NPTF of a size on a side (see [`TaperTolerance`]). `NotFound` for another series or a
/// size the series does not have.
pub fn taper(series: Series, size: Size, side: Side) -> crate::Result<TaperTolerance> {
    if !matches!(series, Series::Npt | Series::Nptf) || !has(series, size) {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "NPT or NPTF thread",
            },
        ));
    }
    let b = npt_basic(size)?;
    let halves = tpi_halves(size).ok_or_else(arith)?;
    let form = if series == Series::Npt {
        npt_form(halves)?
    } else {
        nptf_form(halves)?
    };
    let (gauged_at, exact_basic) = match side {
        Side::External => (GaugePlane::EndOfPipe, b.e0_exact),
        Side::Internal => (GaugePlane::EndOfFitting, b.e1_exact),
    };
    let printed = exact(exact_basic.round(5, Tie::Even))?;
    let t = turn(exact(Ratio::new(i128::from(halves), 2))?);
    Ok(TaperTolerance {
        side,
        gauged_at,
        tolerance_turns: 1,
        pitch_basic: float(Some(printed))?,
        pitch_max: f5(printed + t)?,
        pitch_min: f5(printed - t)?,
        taper_basic_in_per_ft: TAPER_BASIC_IN_PER_FT,
        form,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Straight threads
// ---------------------------------------------------------------------------------------------------------------

fn limits_of(
    class: Class,
    limits: Limits,
    allowance: Option<f64>,
    kept: Vec<KeptAsPrinted>,
) -> ClassLimits {
    ClassLimits {
        class,
        side: class.side(),
        unit: Unit::Inch,
        limits,
        allowance,
        diametral_tolerance: None,
        kept_as_printed: kept,
    }
}

/// `0.06 p^(2/3)` to three places as `rule_uspipe.straight_rule` takes it: the float power of the float pitch,
/// read exactly to twelve places first so that a platform's last bit of `pow` cannot move a rounding.
fn npsm_major_tolerance(n: Ratio) -> crate::Result<Ratio> {
    let p = float((q(1, 1) / n).get())?;
    let v = 0.06 * det::powf(p, 2.0 / 3.0);
    let d = Decimal::exact(v, 12)
        .and_then(|d| d.quantize(3, Rounding::HalfEven))
        .ok_or_else(arith)?;
    Ratio::parse(&d.to_string()).ok_or_else(arith)
}

/// The limits of size of a straight pipe thread (NPSM, NPSL, NPSC, NPSF, NPSI) in a class, inches. `NotFound` for
/// another series, a size the series does not have or a class it does not have.
///
/// With E1 the unrounded basic pitch diameter at the gauging notch ([`Basic::e1_exact`]) and t = 0.0625/n one turn:
///
/// - NPSC (table VII.4, RULES.md `uspipe_npsc`): pitch diameter from E1 - 1.5t to E1 + 1.5t, to four places
///   ("The pitch diameter tolerances correspond to one and one-half turns large or small").
/// - NPSF (table VIII.7, `uspipe_npsf`): largest E1 - 3/8 t, smallest the largest less 1.5t, to four places; three
///   largest values kept as printed ([`NPSF_MAX_KEPT`]).
/// - NPSI (table VIII.8, `uspipe_npsi`): largest E1 + 5/8 t, smallest the rounded largest less 1.5t.
/// - NPSL (table VII.7, `uspipe_npsl`): with E1' the E1 of the superseded L1 for 1/8 and 1/4
///   ([`NPSL_L1_SUPERSEDED`]) and i = t to five places (the printed increase per turn): external largest pitch
///   diameter E1' + 4t (ties to even), internal smallest E1' + 5t (ties up: the one exact tie, 1/4, is printed
///   0.5073); external smallest = largest - 1.5i, internal largest = smallest + 1.5i, all to four; the allowance
///   their difference; the external largest major diameter the largest pitch diameter + 0.666025p and the internal
///   smallest minor diameter the smallest pitch diameter - 0.666025p, to three.
/// - NPSM (table VII.6, `uspipe_npsm`): internal smallest pitch diameter E1 to four places; allowance 0.3 x the
///   2A tolerance to four; external largest = internal smallest - allowance, smallest = largest - 2A tolerance;
///   internal largest = smallest + 2B tolerance; external largest major = largest pitch + 2(0.866025/2 - 0.10825)p
///   to three, smallest major = that less 0.060 p^(2/3) to three; internal smallest minor = smallest pitch -
///   2(0.866025/2 - 0.21651)p to three; internal largest minor an input ([`NPSM_INPUTS`]).
///
/// `Invalid` where the limits would not make a thread ([`Limits::checked_as_thread`]); every size of the
/// handbook's tables makes one, so this only guards the result.
pub fn straight_limits(series: Series, size: Size, class: Class) -> crate::Result<ClassLimits> {
    let out = straight_limits_unchecked(series, size, class)?;
    let limits = out.limits.checked_as_thread()?;
    Ok(ClassLimits { limits, ..out })
}

/// The rule of NPSC, NPSF or NPSI carried to any NPT size, also one beyond the series' table, in the internal class
/// (the one class these series have), inches: the formulas of [`straight_limits`] alone, with no value kept as
/// printed. These are the database's predictions (`rule_uspipe.predictions_list`, `all/rule-predictions.csv`):
/// NPSC 5 and 6 in, where "Table VII.4 stops at 4 in", and NPSF and NPSI 1 1/4, 1 1/2 and 2 in, where "Tables
/// VIII.7 and VIII.8 stop at 1 in"; whether the handbook's series go on to these sizes is not settled, so they are
/// no thread of [`Series::threads`]. `NotFound` for another series or class, or a size NPT does not have; `Invalid`
/// where the limits would not make a thread.
pub fn straight_limits_by_rule(
    series: Series,
    size: Size,
    class: Class,
) -> crate::Result<ClassLimits> {
    if !matches!(series, Series::Npsc | Series::Npsf | Series::Npsi)
        || npt_row(size).is_none()
        || !series.classes().contains(&class)
    {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "NPSC, NPSF or NPSI rule for an NPT size and class",
            },
        ));
    }
    let out = straight_rule(series, size, class, false)?;
    let limits = out.limits.checked_as_thread()?;
    Ok(ClassLimits { limits, ..out })
}

fn straight_limits_unchecked(
    series: Series,
    size: Size,
    class: Class,
) -> crate::Result<ClassLimits> {
    if !matches!(
        series,
        Series::Npsm | Series::Npsl | Series::Npsc | Series::Npsf | Series::Npsi
    ) || !has(series, size)
        || !series.classes().contains(&class)
    {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "straight pipe thread and class",
            },
        ));
    }
    straight_rule(series, size, class, true)
}

/// The construction of [`straight_limits`] for a size NPT has; `with_kept` takes the values kept as printed.
fn straight_rule(
    series: Series,
    size: Size,
    class: Class,
    with_kept: bool,
) -> crate::Result<ClassLimits> {
    let (d, n, l1) = size_inputs(size)?;
    let p = q(1, 1) / n;
    let t = turn(n);
    let e1 = exact_taper(d, n, l1).ok_or_else(arith)?.1;
    let f = |x: Q| float(x.get());
    let pitch_only = |lo: Q, hi: Q| Limits {
        pitch_min: f(lo).ok(),
        pitch_max: f(hi).ok(),
        ..Limits::default()
    };
    let one_and_a_half = q(3, 2);
    match series {
        Series::Npsc => {
            let lo = (e1 - one_and_a_half * t).round(4, Tie::Even);
            let hi = (e1 + one_and_a_half * t).round(4, Tie::Even);
            Ok(limits_of(
                class,
                checked(pitch_only(lo, hi))?,
                None,
                Vec::new(),
            ))
        }
        Series::Npsf => {
            let rule_max = (e1 - q(3, 8) * t).round(4, Tie::Even);
            let kept = NPSF_MAX_KEPT
                .iter()
                .find(|(s, _, _)| with_kept && *s == size.in_sixteenths());
            let (max, feeds, kept_list) = match kept {
                Some(&(_, k, feeds)) => (
                    Q::from(exact(Ratio::from_f64_repr(k.value))?),
                    feeds,
                    vec![k],
                ),
                None => (rule_max, false, Vec::new()),
            };
            let from = if feeds { max } else { rule_max };
            let lo = (from - one_and_a_half * t).round(4, Tie::Even);
            Ok(limits_of(
                class,
                checked(pitch_only(lo, max))?,
                None,
                kept_list,
            ))
        }
        Series::Npsi => {
            let hi = (e1 + q(5, 8) * t).round(4, Tie::Even);
            let lo = (hi - one_and_a_half * t).round(4, Tie::Even);
            Ok(limits_of(
                class,
                checked(pitch_only(lo, hi))?,
                None,
                Vec::new(),
            ))
        }
        Series::Npsl => {
            let l1s = NPSL_L1_SUPERSEDED
                .iter()
                .find(|(s, _)| *s == size.in_sixteenths())
                .map(|&(_, v)| v);
            let l1s = match l1s {
                Some(v) => exact(Ratio::new(v, 10_000))?,
                None => l1,
            };
            let e1s = exact_taper(d, n, l1s).ok_or_else(arith)?.1;
            let inc = t.round(5, Tie::Even);
            let emax = (e1s + q(4, 1) * t).round(4, Tie::Even);
            let imin = (e1s + q(5, 1) * t).round(4, Tie::Up);
            let depth = q(666_025, 1_000_000) * p;
            if class.side() == Side::External {
                let emin = (emax - one_and_a_half * inc).round(4, Tie::Even);
                let limits = Limits {
                    major_max: Some(f((emax + depth).round(3, Tie::Even))?),
                    pitch_max: Some(f(emax)?),
                    pitch_min: Some(f(emin)?),
                    ..Limits::default()
                };
                Ok(limits_of(class, limits, Some(f(imin - emax)?), Vec::new()))
            } else {
                let imax = (imin + one_and_a_half * inc).round(4, Tie::Even);
                let limits = Limits {
                    pitch_min: Some(f(imin)?),
                    pitch_max: Some(f(imax)?),
                    minor_min: Some(f((imin - depth).round(3, Tie::Even))?),
                    ..Limits::default()
                };
                Ok(limits_of(class, limits, None, Vec::new()))
            }
        }
        Series::Npsm => {
            let &(_, t2a, t2b, kmax) = NPSM_INPUTS
                .iter()
                .find(|(s, ..)| *s == size.in_sixteenths())
                .ok_or_else(|| {
                    SolidError::new(OP, ThreadFailure::NotFound { what: "NPSM size" })
                })?;
            let (t2a, t2b) = (q(t2a, 10_000), q(t2b, 10_000));
            let h = q(H_MILLIONTHS, 1_000_000);
            let imin = Q::from(e1).round(4, Tie::Even);
            let allowance = (q(3, 10) * t2a).round(4, Tie::Even);
            let emax = imin - allowance;
            if class == Class::A2 {
                let majmax =
                    (emax + q(2, 1) * (h / q(2, 1) - q(10825, 100_000)) * p).round(3, Tie::Even);
                let majtol = npsm_major_tolerance(n)?;
                let limits = Limits {
                    major_max: Some(f(majmax)?),
                    major_min: Some(f(majmax - majtol)?),
                    pitch_max: Some(f(emax)?),
                    pitch_min: Some(f(emax - t2a)?),
                    ..Limits::default()
                };
                Ok(limits_of(class, limits, Some(f(allowance)?), Vec::new()))
            } else {
                let limits = Limits {
                    pitch_min: Some(f(imin)?),
                    pitch_max: Some(f(imin + t2b)?),
                    minor_max: Some(float(Ratio::new(kmax, 1000))?),
                    minor_min: Some(f((imin - q(2, 1) * (h / q(2, 1) - q(21651, 100_000)) * p)
                        .round(3, Tie::Even))?),
                    ..Limits::default()
                };
                Ok(limits_of(class, limits, None, Vec::new()))
            }
        }
        _ => Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "straight pipe thread",
            },
        )),
    }
}

fn checked(l: Limits) -> crate::Result<Limits> {
    if l.pitch_min.is_none() || l.pitch_max.is_none() {
        Err(arith())
    } else {
        Ok(l)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_tpi_rule_and_the_ranges() {
        let n: Vec<u32> = NPT_SIZES
            .iter()
            .map(|&(s, _, _)| tpi_halves(Size::sixteenths(s)).unwrap())
            .collect();
        assert_eq!(n.iter().filter(|&&h| h == 16).count(), 14);
        assert_eq!(sizes(Series::Npt).len(), 24);
        assert_eq!(sizes(Series::Nptf).len(), 12);
        assert_eq!(sizes(Series::Npsm).len(), 15);
        assert_eq!(sizes(Series::Npsl).len(), 18);
        assert_eq!(sizes(Series::Npsc).len(), 13);
        assert_eq!(sizes(Series::Npsf).len(), 7);
        assert_eq!(sizes(Series::Npsi).len(), 7);
        assert_eq!(
            NPSM_INPUTS.map(|r| r.0).to_vec(),
            sizes(Series::Npsm)
                .iter()
                .map(|s| s.in_sixteenths())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn e0_of_3_in_is_the_even_tie() {
        let b = npt_basic(Size::sixteenths(48)).unwrap();
        assert_eq!(b.e0_exact, Ratio::parse("3.340625").unwrap());
        assert_eq!(b.e0, 3.34062);
    }
}
