//! Buttress threads: the inch buttress thread of the federal handbook (7 degree pressure flank, 45 degree clearance
//! flank) in classes 1, 2 and 3, and the metric buttress thread S of DIN 513 (3 and 30 degree flanks).
//!
//! # Inch buttress
//!
//! Handbook H28 (1957) Part III, section XIV, as `h28_power.py` reads it. The handbook introduces no mandatory
//! series: it recommends preferred diameters (par. 4) and preferred pitches (par. 5), and suggests which pitches go
//! with each range of diameters. [`Series::Inch`] is that list, 35 diameters from 1/2 to 24 in with their suggested
//! pitches (237 threads). [`Thread::inch`] makes a thread on any other diameter from 1/2 to 24 in with a pitch of
//! the preferred list; the same rules give its limits.
//!
//! Limits ([`Thread::limits`], [`limits`]), in inches, for both sides of each class:
//!
//! - the pitch diameter tolerance by the handbook's formula (par. 6 (a), with a length of engagement of ten
//!   pitches): `0.002 cbrt(D) + 0.0173 sqrt(p)` for class 2, two thirds of it for class 3, one and a half times it
//!   for class 1, from the two increments of table XIV.3, worked out from their formulas ([`diameter_increment`],
//!   [`pitch_increment`]) to the values the table prints. Where
//!   the class's table prints a cell, its value is taken; every printed cell is the formula's value but the seven
//!   of [`KEPT_AS_PRINTED`] (one unit away, taken as printed) and the one of [`MISPRINTS_NOT_FOLLOWED`] (the
//!   formula stands). Where the table leaves the cell blank, the formula is worked out;
//! - the allowance G, the same for the three classes: the class 3 pitch diameter tolerance (par. 7, table XIV.5),
//!   taken off the major, pitch and minor diameters of the external thread; the internal thread starts at basic;
//! - the tolerance on the major diameter of the external thread and on the minor diameter of the internal thread
//!   by range ([`CREST_TOLERANCE`]);
//! - the two root limits (the smallest minor diameter of the external thread, the largest major diameter of the
//!   internal thread) 0.80803 p from the pitch diameter limit, for an adequate wall; [`Wall::ThinTubing`] gives
//!   the handbook's 0.72542 p for thin-walled tubing.
//!
//! Every one of the six limits is given for both sides, so `Class` has no side and [`Thread::limits`] takes the
//! side, as in the Acme family.
//!
//! # Metric buttress
//!
//! The sizes of [`Series::Metric`] are ISO 2902's general plan (taken from [`crate::threads::trapezoidal::plan`]) from 10 to
//! 300 mm, without the diameter 11 mm and without the pitch 1.5 mm, less the five pairs of [`METRIC_HELD_OUT`]
//! (RULES.md `series_buttress_metric`, `noformula_din513_sizes`). The basic dimensions are `d2 = d - 0.75 P`,
//! `D1 = d - 1.5 P` and the root `d3 = d - 2 x 0.86777 P` (`build_all.buttress_3_30`), in millimetres. The metric
//! thread has no limits here: no free source gives them, and [`Thread::limits`] says so.

use core::fmt;

use crate::threads::num::{inch_decimal_label, inch_fraction_label, parse_fraction, r4};
use crate::threads::trapezoidal::{self, Pitch};
use crate::threads::types::{checked_positive, Limits, Provenance, Side};
use crate::threads::ThreadFailure;
use crate::SolidError;

#[cfg(test)]
pub(crate) mod oracle;

/// The operation the failures of this module name.
const OP: &str = "threads::buttress";

// ---------------------------------------------------------------------------------------------------------------
// Form constants
// ---------------------------------------------------------------------------------------------------------------

/// The pressure flank of the inch buttress thread, degrees from the normal to the axis (handbook sec. XIV,
/// figure XIV.1).
pub const PRESSURE_FLANK_DEGREES: f64 = 7.0;
/// The clearance flank of the inch buttress thread, degrees from the normal to the axis (figure XIV.1).
pub const CLEARANCE_FLANK_DEGREES: f64 = 45.0;

/// h, the basic height of thread engagement, times the pitch (figure XIV.1 notation, table XIV.1;
/// `h28_power.BUTTRESS_FORM`). The basic pitch diameter is D - h, the minor diameter of the internal thread D - 2h.
pub const ENGAGEMENT_HEIGHT: f64 = 0.6;
/// H, the height of the sharp-V thread, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const SHARP_V_HEIGHT: f64 = 0.89064;
/// f, the crest truncation, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const CREST_TRUNCATION: f64 = 0.14532;
/// hs = hn, the height of the thread of either member, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const THREAD_HEIGHT: f64 = 0.66271;
/// s, the root truncation, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const ROOT_TRUNCATION: f64 = 0.08261;
/// r, the root radius, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const ROOT_RADIUS: f64 = 0.07141;
/// F, the width of the flat at the crest, times the pitch (figure XIV.1; `h28_power.BUTTRESS_FORM`).
pub const CREST_WIDTH: f64 = 0.16316;
/// The basic major diameter of the internal thread is D + 0.12542 p (figure XIV.1 notation: "Dn = D + 0.12542p";
/// `build_limits.buttress_limits`, `build_all.buttress_7_45`).
pub const INTERNAL_MAJOR_FACTOR: f64 = 0.12542;
/// The basic minor diameter of the external thread is D - 1.32542 p (figure XIV.1 notation: "Ks = D - 1.32542p
/// - G"; 2 hs).
pub const EXTERNAL_MINOR_FACTOR: f64 = 1.32542;
/// The root limits for an adequate wall: largest major diameter of the internal thread = largest pitch diameter +
/// 0.80803 p, smallest minor diameter of the external thread = smallest pitch diameter - 0.80803 p (figure XIV.1
/// notation, text lines 2503 to 2509).
pub const ROOT_LIMIT_ADEQUATE_WALL: f64 = 0.80803;
/// The root limits on relatively thin-walled tubing, 0.72542 p in place of 0.80803 p (note to figure XIV.1, text
/// lines 2517 to 2523: "This will give max Dn = max pitch diam of internal thread (nut) + 0.72542p and min Ks =
/// min pitch diam of external thread (screw) - 0.72542p").
pub const ROOT_LIMIT_THIN_WALL: f64 = 0.72542;

/// The flank angles of the metric buttress thread S, degrees (`build_all.buttress_3_30`: "3 and 30 degree
/// flanks").
pub const METRIC_FLANK_DEGREES: (f64, f64) = (3.0, 30.0);
/// The pitch diameter of the metric buttress thread is d - 0.75 P (`build_all.buttress_3_30`; RULES.md
/// `noformula_din513_printed`).
pub const METRIC_PITCH_DIAMETER_FACTOR: f64 = 0.75;
/// The minor diameter of the internal metric buttress thread is d - 1.5 P (`build_all.buttress_3_30`).
pub const METRIC_INTERNAL_MINOR_FACTOR: f64 = 1.5;
/// h3, the depth of the root of the external metric buttress thread below the major diameter on each side, times
/// the pitch: the five-place constant both publishers' tables were worked out with (`build_all.buttress_3_30`:
/// "their printed d3 values fix 2 h3 between 1.7355375 and 1.7355417; the six-place 0.867767 lies just outside";
/// RULES.md `noformula_din513_printed`).
pub const METRIC_ROOT_DEPTH: f64 = 0.86777;

// ---------------------------------------------------------------------------------------------------------------
// Series
// ---------------------------------------------------------------------------------------------------------------

/// The preferred nominal major diameters, sixteenths of an inch: 1/2, 9/16, 5/8, 11/16, 3/4, 7/8, 1, 1 1/8, 1 1/4,
/// 1 3/8, 1 1/2, 1 3/4, 2, 2 1/4, 2 1/2, 2 3/4, 3, 3 1/2, 4, 4 1/2, 5, 5 1/2, 6, 7, 8, 9, 10, 11, 12, 14, 16, 18,
/// 20, 22, 24 in. Handbook sec. XIV par. 4 (text line 2438: "selected wherever possible from the following
/// geometric (20) series"), page 29 as read from the page image (`apply_primary.PREFERRED`); the column "Preferred
/// diameters" of tables XIV.2 to XIV.5 lists the same. RULES.md `series_buttress_inch` describes them as the R20
/// numbers rounded to inch fractions, a rule fitted to all 35 sizes, so the printed list is the true input (the
/// unit test `r20_rule_gives_the_preferred_diameters` checks the description).
pub const PREFERRED_DIAMETERS_SIXTEENTHS: [u16; 35] = [
    8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 56, 64, 72, 80, 88, 96, 112,
    128, 144, 160, 176, 192, 224, 256, 288, 320, 352, 384,
];

/// The preferred pitches, threads per inch times four, from the finest: 20, 16, 12, 10, 8, 6, 5, 4, 3, 2 1/2, 2,
/// 1 1/2, 1 1/4, 1. Handbook sec. XIV par. 5 (text line 2458: "the following geometric (10) series"),
/// `h28_power.BUTTRESS_TPI`; the columns of tables XIV.1 to XIV.5. RULES.md `series_buttress_inch` gives the rule
/// (the R10 numbers from 1 to 20, rounded down to a whole number from 3 up and to a quarter below 3), checked by the
/// unit test `r10_rule_gives_the_preferred_pitches`.
pub const TPI_QUARTERS: [u16; 14] = [80, 64, 48, 40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4];

/// The diameter ranges of the tolerance tables, sixteenths of an inch: from 1/2 to 11/16, over 11/16 to 1, over 1
/// to 1 1/2, over 1 1/2 to 2 1/2, over 2 1/2 to 4, over 4 to 6, over 6 to 10, over 10 to 16, over 16 to 24
/// (tables XIV.2 to XIV.5, column "Major diameter"; `h28_power.BUTTRESS_RANGES`). A diameter on a boundary belongs
/// to the lower range.
pub const RANGE_BOUNDS_SIXTEENTHS: [u16; 10] = [8, 11, 16, 24, 40, 64, 96, 160, 256, 384];

/// The pitches the handbook suggests for each diameter range, as (index of the finest in [`TPI_QUARTERS`], number
/// of pitches): 20 to 12; 16 to 10; 16 to 6; 16 to 4; 16 to 4; 12 to 3; 10 to 2; 10 to 1 1/4; 8 to 1. Handbook sec.
/// XIV par. 5, "The following suggestions are made regarding suitable associations of diameters and pitches"
/// (text lines 2473 to 2490; `apply_primary.SUGGESTED`, `rule_series.BUTT_ASSOC`). They are also the cells the
/// class 2 table prints (unit test `suggested_pitches_are_the_class_2_cells`).
pub const SUGGESTED_PITCHES: [(u8, u8); 9] = [
    (0, 3),
    (1, 3),
    (1, 5),
    (1, 7),
    (1, 7),
    (2, 7),
    (3, 8),
    (3, 10),
    (4, 10),
];

/// The series of buttress threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Series {
    /// The inch buttress thread: the handbook's preferred diameters with the pitches it suggests for each.
    Inch,
    /// The metric buttress thread S of DIN 513 on ISO 2902's plan.
    Metric,
}

impl Series {
    /// Both series.
    pub const ALL: [Series; 2] = [Series::Inch, Series::Metric];

    /// The series' name: `inch buttress` or `metric buttress`.
    pub const fn name(self) -> &'static str {
        match self {
            Series::Inch => "inch buttress",
            Series::Metric => "metric buttress",
        }
    }

    /// The series of a name, in any case: `inch buttress`, `inch`, `N BUTT`, `BUTT`, `ANSI B1.9`; `metric
    /// buttress`, `metric`, `DIN 513`, `S`.
    pub fn from_name(name: &str) -> Option<Series> {
        let n = name.trim().to_ascii_lowercase();
        match n.as_str() {
            "inch buttress" | "inch" | "n butt" | "butt" | "ansi b1.9" | "buttress, inch" => {
                Some(Series::Inch)
            }
            "metric buttress" | "metric" | "din 513" | "din513" | "s" | "buttress, metric" => {
                Some(Series::Metric)
            }
            _ => None,
        }
    }

    /// The threads of the series: the inch threads by preferred diameter, each from the finest suggested pitch;
    /// the metric threads by diameter, each from the largest pitch.
    pub fn threads(self) -> Vec<Thread> {
        let mut out = Vec::new();
        match self {
            Series::Inch => {
                for &s in &PREFERRED_DIAMETERS_SIXTEENTHS {
                    let size = u32::from(s) * SIXTEENTH;
                    for tpi in suggested_tpis(f64::from(s) / 16.0) {
                        out.push(Thread {
                            kind: Kind::Inch { size, tpi },
                        });
                    }
                }
            }
            Series::Metric => {
                for line in trapezoidal::plan() {
                    for pitch in line.pitches() {
                        if is_metric_pair(line.diameter_mm, pitch) {
                            out.push(Thread {
                                kind: Kind::Metric {
                                    diameter: line.diameter_mm,
                                    pitch,
                                },
                            });
                        }
                    }
                }
            }
        }
        out
    }
}

impl fmt::Display for Series {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The metric series starts at this diameter of ISO 2902's plan, millimetres (RULES.md `noformula_din513_sizes`:
/// "from 10 to 300 mm").
pub const METRIC_FROM_MM: u16 = 10;
/// A diameter of ISO 2902's plan the metric series leaves out, millimetres (RULES.md `noformula_din513_sizes`:
/// "without diameter 11"; "Without the diameter 11 exclusion S11x2 and S11x3 would be extra").
pub const METRIC_DIAMETERS_LEFT_OUT: [u16; 1] = [11];
/// A pitch of ISO 2902's plan the metric series leaves out, micrometres (RULES.md `noformula_din513_sizes`:
/// "without the 1.5 mm pitch").
pub const METRIC_PITCHES_LEFT_OUT_UM: [u32; 1] = [1500];

/// Pairs the rule gives that are held out of the metric series: 180, 185, 190, 195 and 200 mm with pitch 18 mm,
/// as (diameter mm, pitch um). RULES.md `series_buttress_metric`, exceptions: "A publisher's pitch diameters for 180
/// to 200 mm imply pitch 16 (d - 0.75 x 16), while the trapezoidal plan gives 18; DIN 513 itself was never read, so
/// the pair is held in catalogue/rejected.csv and must not be published from the rule." ISO 2902 itself prints 18
/// (downloads/iso-previews/ISO-2902-2016-sample.txt: "180 28 18 8"); whether DIN 513 uses 16 or 18 is open, so
/// neither pitch is given at these diameters.
pub const METRIC_HELD_OUT: [(u16, u32); 5] = [
    (180, 18000),
    (185, 18000),
    (190, 18000),
    (195, 18000),
    (200, 18000),
];

fn is_metric_pair(diameter: u16, pitch: Pitch) -> bool {
    let in_plan = trapezoidal::plan_line(diameter).is_some_and(|l| l.pitches().contains(&pitch));
    in_plan
        && diameter >= METRIC_FROM_MM
        && !METRIC_DIAMETERS_LEFT_OUT.contains(&diameter)
        && !METRIC_PITCHES_LEFT_OUT_UM.contains(&pitch.um())
        && !METRIC_HELD_OUT.contains(&(diameter, pitch.um()))
}

/// Whether the rule of the metric series (the plan from 10 mm, without 11 mm and 1.5 mm) gives this pair, before
/// [`METRIC_HELD_OUT`] is taken off: true for the five held-out pairs as well.
pub fn metric_rule_gives(diameter_mm: u16, pitch: Pitch) -> bool {
    trapezoidal::plan_line(diameter_mm).is_some_and(|l| l.pitches().contains(&pitch))
        && diameter_mm >= METRIC_FROM_MM
        && !METRIC_DIAMETERS_LEFT_OUT.contains(&diameter_mm)
        && !METRIC_PITCHES_LEFT_OUT_UM.contains(&pitch.um())
}

// ---------------------------------------------------------------------------------------------------------------
// Threads per inch
// ---------------------------------------------------------------------------------------------------------------

/// A pitch of the handbook's preferred list ([`TPI_QUARTERS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tpi(u8);

impl Tpi {
    /// Every preferred pitch, from the finest (20 threads per inch) to the coarsest (1).
    pub const ALL: [Tpi; 14] = [
        Tpi(0),
        Tpi(1),
        Tpi(2),
        Tpi(3),
        Tpi(4),
        Tpi(5),
        Tpi(6),
        Tpi(7),
        Tpi(8),
        Tpi(9),
        Tpi(10),
        Tpi(11),
        Tpi(12),
        Tpi(13),
    ];

    /// The pitch of this many threads per inch, if it is in the preferred list. The number must be the value
    /// exactly (`2.5` finds a pitch, `2.4999` does not), as the handbook's tables have a column for each.
    pub fn from_f64(tpi: f64) -> Option<Tpi> {
        Tpi::ALL.into_iter().find(|t| t.value() == tpi)
    }

    /// The pitch of this many quarter threads per inch (`10` is 2 1/2 threads per inch).
    pub fn from_quarters(quarters: u16) -> Option<Tpi> {
        Tpi::ALL.into_iter().find(|t| t.quarters() == quarters)
    }

    /// Threads per inch times four.
    pub fn quarters(self) -> u16 {
        TPI_QUARTERS.get(usize::from(self.0)).copied().unwrap_or(4)
    }

    /// Threads per inch.
    pub fn value(self) -> f64 {
        f64::from(self.quarters()) / 4.0
    }

    /// The position in [`TPI_QUARTERS`].
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The threads per inch as a designation writes them: `20`, `2.5`, `1.25`.
    pub fn label(self) -> String {
        let q = self.quarters();
        match q % 4 {
            0 => format!("{}", q / 4),
            2 => format!("{}.5", q / 4),
            r => format!("{}.{}", q / 4, r * 25),
        }
    }
}

impl fmt::Display for Tpi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Tolerances: the true inputs
// ---------------------------------------------------------------------------------------------------------------

/// The factor of the diameter increment of the pitch diameter tolerance, 0.002 in, in 0.00001 in: the increment is
/// 0.002 cbrt(D), D the mean diameter of the range in inches. Table XIV.3, column "Diameter increment,
/// 0.002 cbrt(D)", and par. 6 (a) (`h28_power.BUTTRESS_DIAMETER_INCREMENT`).
pub const DIAMETER_INCREMENT_FACTOR: u32 = 200;

/// The factor of the pitch increment of the pitch diameter tolerance, 0.0173 in, in 0.00001 in: the increment is
/// 0.0173 sqrt(p), p the pitch in inches. Table XIV.3, row "Pitch increment 0.0173 sqrt(p)", and par. 6 (a)
/// (`h28_power.BUTTRESS_PITCH_INCREMENT`).
pub const PITCH_INCREMENT_FACTOR: u32 = 1730;

/// The diameter increment of a range, in 0.00001 in: 0.002 times the cube root of the range's mean diameter
/// ([`RANGE_BOUNDS_SIXTEENTHS`]), to the nearest unit, a tie going to the even unit. Worked out exactly, so it is
/// the value table XIV.3 prints for each of the nine ranges (`tests/buttress.rs` `increments_are_table_xiv_3`).
/// `None` for a range outside the tables.
pub fn diameter_increment(range: usize) -> Option<u32> {
    let lo = i128::from(*RANGE_BOUNDS_SIXTEENTHS.get(range)?);
    let hi = i128::from(*RANGE_BOUNDS_SIXTEENTHS.get(range.checked_add(1)?)?);
    // the increment cubed: factor^3 times the mean diameter (lo + hi) / 32 in
    let f = i128::from(DIAMETER_INCREMENT_FACTOR);
    nearest_root(
        f.checked_mul(f)?
            .checked_mul(f)?
            .checked_mul(lo.checked_add(hi)?)?,
        32,
        3,
    )
}

/// The pitch increment of a preferred pitch, in 0.00001 in: 0.0173 times the square root of the pitch, to the
/// nearest unit, a tie going to the even unit (16 threads per inch gives 432.5, so 432). Worked out exactly, so it
/// is the value table XIV.3 prints for each of the fourteen pitches (`tests/buttress.rs`
/// `increments_are_table_xiv_3`).
pub fn pitch_increment(tpi: Tpi) -> Option<u32> {
    // the increment squared: factor^2 times the pitch, 4 / quarters in
    let f = i128::from(PITCH_INCREMENT_FACTOR);
    nearest_root(
        f.checked_mul(f)?.checked_mul(4)?,
        i128::from(tpi.quarters()),
        2,
    )
}

/// The whole number nearest the `k`-th root (2 or 3) of `num / den`, a tie going to the even number, worked out
/// with whole numbers only. `None` for a value that is not positive or a root above 10^6.
fn nearest_root(num: i128, den: i128, k: u32) -> Option<u32> {
    if num <= 0 || den <= 0 || !(2..=3).contains(&k) {
        return None;
    }
    // (2n + 1)^k den against 2^k num says whether the root is above or below n + 1/2, exactly
    let twice_k = 2i128.checked_pow(k)?.checked_mul(num)?;
    let odd = |n: i128| -> Option<i128> {
        n.checked_mul(2)?
            .checked_add(1)?
            .checked_pow(k)?
            .checked_mul(den)
    };
    // the root is below n + 1/2 for the first n where (2n + 1)^k den passes 2^k num; a bisection over a fixed
    // range, so the search ends
    let (mut lo, mut hi) = (0i128, 1_000_000i128);
    if odd(hi)? <= twice_k {
        return None;
    }
    while lo < hi {
        let mid = lo.checked_add(hi)? / 2;
        if odd(mid)? <= twice_k {
            lo = mid.checked_add(1)?;
        } else {
            hi = mid;
        }
    }
    // now n = lo: the root lies in (lo - 1/2, lo + 1/2], or on lo - 1/2 exactly
    let n = if lo > 0 && odd(lo - 1)? == twice_k {
        // a tie between lo - 1 and lo
        if lo % 2 == 0 {
            lo
        } else {
            lo - 1
        }
    } else {
        lo
    };
    u32::try_from(n).ok()
}

/// The tolerance on the major diameter of the external thread and on the minor diameter of the internal thread,
/// by class (1, 2, 3) and range, in 0.0001 in: the last column of tables XIV.4, XIV.3 and XIV.2
/// (`h28_power.BUTTRESS_CREST`). No formula is given for it: a true input.
pub const CREST_TOLERANCE: [[u16; 9]; 3] = [
    [50, 50, 60, 60, 60, 80, 100, 110, 130],
    [40, 40, 50, 50, 50, 70, 80, 90, 100],
    [30, 30, 40, 50, 50, 60, 60, 70, 80],
];

/// Which cells each class's table prints, by class (1, 2, 3) and range, as (index of the finest pitch in
/// [`TPI_QUARTERS`], number of pitches): tables XIV.4 (class 1), XIV.3 (class 2), XIV.2 (class 3), as read from
/// the page images (`h28_power.BUTTRESS_PRINTED`, the threads per inch before each colon and the number of values
/// after it). The class 1 table leaves the finest pitch of most ranges blank.
pub const PRINTED_CELLS: [[(u8, u8); 9]; 3] = [
    [
        (0, 3),
        (1, 3),
        (2, 4),
        (2, 6),
        (2, 6),
        (3, 6),
        (3, 8),
        (4, 9),
        (4, 10),
    ],
    [
        (0, 3),
        (1, 3),
        (1, 5),
        (1, 7),
        (1, 7),
        (2, 7),
        (3, 8),
        (3, 10),
        (4, 10),
    ],
    [
        (0, 3),
        (1, 3),
        (1, 5),
        (1, 7),
        (1, 7),
        (2, 7),
        (3, 8),
        (3, 10),
        (4, 10),
    ],
];

/// A cell of a tolerance table, named by class, diameter range and pitch, with what the table prints there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintedCell {
    /// The table's class.
    pub class: Class,
    /// The diameter range, an index into the ranges of [`RANGE_BOUNDS_SIXTEENTHS`].
    pub range: u8,
    /// The pitch.
    pub tpi_quarters: u16,
    /// The printed value, in 0.0001 in.
    pub printed_units: u16,
    /// The printed value as the table writes it.
    pub printed: &'static str,
    /// Where the cell stands and what it is.
    pub why: &'static str,
}

impl PrintedCell {
    /// The printed value in inches.
    pub fn printed_in(&self) -> f64 {
        f64::from(self.printed_units) / 10000.0
    }

    /// The formula's value for this cell, in 0.0001 in.
    pub fn formula_units(&self) -> Option<u32> {
        formula_units(
            usize::from(self.range),
            Tpi::from_quarters(self.tpi_quarters)?,
            self.class,
        )
    }
}

/// The printed cells one unit (0.0001 in) from what the formula gives with the table's own increments; the
/// handbook's tables do not all follow one rounding of the formula. They are taken as printed
/// (`h28_power.BUTTRESS_ONE_OFF`; `h28_power.py` asserts that every other printed cell is the formula's value, and
/// the oracle test shows the same through every row of the limits file). The class 3 cells are also the
/// allowances of every class.
pub const KEPT_AS_PRINTED: [PrintedCell; 7] = [
    kept(
        Class::C1,
        1,
        48,
        104,
        "0.0104",
        "table XIV.4, over 11/16 to 1 in, 12 threads per inch; the formula gives 0.0103",
    ),
    kept(
        Class::C1,
        1,
        40,
        111,
        "0.0111",
        "table XIV.4, over 11/16 to 1 in, 10 threads per inch; the formula gives 0.0110",
    ),
    kept(
        Class::C1,
        4,
        20,
        160,
        "0.0160",
        "table XIV.4, over 2 1/2 to 4 in, 5 threads per inch; the formula gives 0.0161",
    ),
    kept(
        Class::C1,
        8,
        20,
        197,
        "0.0197",
        "table XIV.4, over 16 to 24 in, 5 threads per inch; the formula gives 0.0198",
    ),
    kept(
        Class::C2,
        8,
        32,
        115,
        "0.0115",
        "table XIV.3, over 16 to 24 in, 8 threads per inch; the formula gives 0.0116",
    ),
    kept(
        Class::C3,
        1,
        64,
        42,
        "0.0042",
        "table XIV.2 (and the allowance of table XIV.5), over 11/16 to 1 in, 16 threads per inch; the formula gives 0.0041",
    ),
    kept(
        Class::C3,
        7,
        5,
        135,
        "0.0135",
        "table XIV.2 (and the allowance of table XIV.5), over 10 to 16 in, 1 1/4 threads per inch; the formula gives 0.0134",
    ),
];

const fn kept(
    class: Class,
    range: u8,
    tpi_quarters: u16,
    printed_units: u16,
    printed: &'static str,
    why: &'static str,
) -> PrintedCell {
    PrintedCell {
        class,
        range,
        tpi_quarters,
        printed_units,
        printed,
        why,
    }
}

/// The printed cell that cannot be meant: table XIV.4 (class 1), from 1/2 to 11/16 in, 12 threads per inch prints
/// 0.0067, the class 2 value of the same cell; 1 1/2 times class 2 is 0.0100, which the formula gives and which
/// stands (`h28_power.BUTTRESS_MISPRINTS`; the scan's text layer shows the 0.0067 too, text line 2659).
pub const MISPRINTS_NOT_FOLLOWED: [PrintedCell; 1] = [PrintedCell {
    class: Class::C1,
    range: 0,
    tpi_quarters: 48,
    printed_units: 67,
    printed: "0.0067",
    why: "table XIV.4 prints 0.0067 here, which is the class 2 value of the same cell; 1 1/2 times class 2 is 0.0100",
}];

// ---------------------------------------------------------------------------------------------------------------
// Classes
// ---------------------------------------------------------------------------------------------------------------

/// The tolerance classes of the inch buttress thread (handbook sec. XIV par. 6). Each class has both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// Class 1 (free): 1 1/2 times the class 2 tolerances (table XIV.4).
    C1,
    /// Class 2 (medium): the formula's tolerances (table XIV.3).
    C2,
    /// Class 3 (close): 2/3 of the class 2 tolerances (table XIV.2).
    C3,
}

impl Class {
    /// The three classes.
    pub const ALL: [Class; 3] = [Class::C1, Class::C2, Class::C3];

    /// `1`, `2` or `3`, as the handbook numbers them.
    pub const fn name(self) -> &'static str {
        match self {
            Class::C1 => "1",
            Class::C2 => "2",
            Class::C3 => "3",
        }
    }

    /// The handbook's word for the class: `free`, `medium`, `close`.
    pub const fn word(self) -> &'static str {
        match self {
            Class::C1 => "free",
            Class::C2 => "medium",
            Class::C3 => "close",
        }
    }

    /// The class of a name, in any case: `1`, `class 1`, `free` (and so on).
    pub fn from_name(name: &str) -> Option<Class> {
        let n = name.trim().to_ascii_lowercase();
        let n = n.strip_prefix("class").map_or(n.as_str(), str::trim);
        Class::ALL
            .into_iter()
            .find(|c| c.name() == n || c.word() == n)
    }

    /// The factor on the class 2 tolerance as (numerator, denominator): class 1 3/2, class 2 1/1, class 3 2/3
    /// (par. 6 (a): "Class 3 (close) tolerances are 2/3 of class 2 (medium) tolerances, and class 1 (free)
    /// tolerances are 1 1/2 times class 2 (medium) tolerances"; `h28_power.BUTTRESS_FACTOR`).
    pub const fn factor(self) -> (u32, u32) {
        match self {
            Class::C1 => (3, 2),
            Class::C2 => (1, 1),
            Class::C3 => (2, 3),
        }
    }

    const fn index(self) -> usize {
        match self {
            Class::C1 => 0,
            Class::C2 => 1,
            Class::C3 => 2,
        }
    }
}

impl fmt::Display for Class {
    /// `class 2`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "class {}", self.name())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The construction
// ---------------------------------------------------------------------------------------------------------------

/// Ten-thousandths of an inch in a sixteenth.
const SIXTEENTH: u32 = 625;
/// The smallest and largest diameter of the handbook's tables, inches.
const D_MIN: f64 = 0.5;
const D_MAX: f64 = 24.0;

/// The row of the tolerance tables a major diameter in inches belongs to (from 1/2 to 11/16, over 11/16 to 1,
/// ...), or `None` outside 1/2 to 24 in. As `h28_power.buttress_range`, with its slack of 1e-9 in.
pub fn range_of(d: f64) -> Option<usize> {
    if !d.is_finite() {
        return None;
    }
    let bound = |i: usize| RANGE_BOUNDS_SIXTEENTHS.get(i).map(|&s| f64::from(s) / 16.0);
    if !(bound(0)? - 1e-9 <= d && d <= bound(9)? + 1e-9) {
        return None;
    }
    (0..9).find(|&i| bound(i + 1).is_some_and(|b| d <= b + 1e-9))
}

fn window_contains(window: Option<&(u8, u8)>, tpi: Tpi) -> bool {
    window.is_some_and(|&(first, n)| {
        let i = tpi.index();
        i >= usize::from(first) && i < usize::from(first) + usize::from(n)
    })
}

/// Whether the handbook suggests this pitch for a major diameter (inches) in its range ([`SUGGESTED_PITCHES`]).
pub fn is_suggested(d: f64, tpi: Tpi) -> bool {
    range_of(d).is_some_and(|i| window_contains(SUGGESTED_PITCHES.get(i), tpi))
}

fn suggested_tpis(d: f64) -> Vec<Tpi> {
    Tpi::ALL
        .into_iter()
        .filter(|&t| is_suggested(d, t))
        .collect()
}

/// Whether the class's table prints a cell for this range and pitch ([`PRINTED_CELLS`]).
pub fn is_printed(class: Class, range: usize, tpi: Tpi) -> bool {
    PRINTED_CELLS
        .get(class.index())
        .is_some_and(|w| window_contains(w.get(range), tpi))
}

/// The pitch diameter tolerance by the handbook's formula, in 0.0001 in: the two increments of table XIV.3 times
/// the class's factor, a tie going up (`h28_power.buttress_formula`). `None` for a range outside the tables.
pub fn formula_units(range: usize, tpi: Tpi, class: Class) -> Option<u32> {
    let di = diameter_increment(range)?;
    let pi = pitch_increment(tpi)?;
    let (up, down) = class.factor();
    let total = di.checked_add(pi)?.checked_mul(up)?; // in 0.00001 in, times `down`
    total.checked_add(5 * down)?.checked_div(10 * down)
}

/// Where a tolerance or an allowance of a thread comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableValue {
    /// The table prints it, and it is the formula's value.
    Printed,
    /// The table prints it one unit from the formula, and it is taken as printed.
    KeptAsPrinted(&'static PrintedCell),
    /// The table leaves the cell blank, and the formula is worked out. `suggested` says whether the pitch is one
    /// the handbook suggests for the diameter's range.
    NotPrinted {
        /// Whether the pitch is among the pitches the handbook suggests for this range.
        suggested: bool,
    },
    /// The table prints a value that cannot be meant; the formula stands.
    MisprintNotFollowed(&'static PrintedCell),
}

impl TableValue {
    /// Whether the value is the one the table prints.
    pub const fn from_table(self) -> bool {
        matches!(self, TableValue::Printed | TableValue::KeptAsPrinted(_))
    }
}

/// The tolerances and the allowance of one class for one diameter and pitch, inches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerances {
    /// The class.
    pub class: Class,
    /// The diameter range (index into the ranges of [`RANGE_BOUNDS_SIXTEENTHS`]).
    pub range: usize,
    /// The pitch.
    pub tpi: Tpi,
    /// The pitch diameter tolerance, external and internal threads.
    pub pitch_diameter: f64,
    /// Where the pitch diameter tolerance comes from.
    pub pitch_diameter_from: TableValue,
    /// The tolerance on the major diameter of the external thread and the minor diameter of the internal thread.
    pub crest: f64,
    /// The allowance G on the external thread: the class 3 pitch diameter tolerance, whatever the class.
    pub allowance: f64,
    /// Where the allowance comes from (the class 3 table).
    pub allowance_from: TableValue,
}

impl Tolerances {
    /// `table` when both the pitch diameter tolerance and the allowance are the tables' values, `formula`
    /// otherwise (`h28_power.buttress_tolerance`, the key `from`).
    pub const fn provenance(&self) -> Provenance {
        if self.pitch_diameter_from.from_table() && self.allowance_from.from_table() {
            Provenance::Table
        } else {
            Provenance::Formula
        }
    }
}

fn cell(class: Class, range: usize, tpi: Tpi) -> crate::Result<(u32, TableValue)> {
    let formula = formula_units(range, tpi, class).ok_or_else(|| {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "pitch diameter tolerance",
            },
        )
    })?;
    let named = |c: &&PrintedCell| {
        c.class == class && usize::from(c.range) == range && c.tpi_quarters == tpi.quarters()
    };
    if let Some(m) = MISPRINTS_NOT_FOLLOWED.iter().find(named) {
        return Ok((formula, TableValue::MisprintNotFollowed(m)));
    }
    if !is_printed(class, range, tpi) {
        let suggested = window_contains(SUGGESTED_PITCHES.get(range), tpi);
        return Ok((formula, TableValue::NotPrinted { suggested }));
    }
    if let Some(k) = KEPT_AS_PRINTED.iter().find(named) {
        return Ok((u32::from(k.printed_units), TableValue::KeptAsPrinted(k)));
    }
    Ok((formula, TableValue::Printed))
}

/// The tolerances and allowance the handbook gives a thread of a class (`h28_power.buttress_tolerance`). The
/// diameter in inches from 1/2 to 24 (with 1e-9 in of slack), the threads per inch one of the preferred list.
/// [`ThreadFailure::Invalid`] where a tolerance or the allowance would not be above zero (none of the tables'
/// cells or formulas gives one, so this only guards the result).
pub fn tolerances(diameter_in: f64, tpi: f64, class: Class) -> crate::Result<Tolerances> {
    let (range, tpi) = checked(diameter_in, tpi)?;
    let (pitch, pitch_from) = cell(class, range, tpi)?;
    let (allowance, allowance_from) = cell(Class::C3, range, tpi)?;
    let crest = CREST_TOLERANCE
        .get(class.index())
        .and_then(|r| r.get(range))
        .copied()
        .ok_or_else(|| {
            SolidError::new(
                OP,
                ThreadFailure::Arithmetic {
                    what: "crest tolerance",
                },
            )
        })?;
    let positive = |x: u32, why| checked_positive(why, f64::from(x) / 10000.0);
    Ok(Tolerances {
        class,
        range,
        tpi,
        pitch_diameter: positive(
            pitch,
            "the pitch diameter tolerance would not be above zero",
        )?,
        pitch_diameter_from: pitch_from,
        crest: positive(
            u32::from(crest),
            "the crest tolerance would not be above zero",
        )?,
        allowance: positive(allowance, "the allowance would not be above zero")?,
        allowance_from,
    })
}

fn checked(diameter_in: f64, tpi: f64) -> crate::Result<(usize, Tpi)> {
    if !diameter_in.is_finite() {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFinite { what: "diameter" },
        ));
    }
    if !tpi.is_finite() {
        return Err(SolidError::new(
            OP,
            ThreadFailure::NotFinite {
                what: "threads per inch",
            },
        ));
    }
    let range = range_of(diameter_in).ok_or_else(|| {
        SolidError::new(
            OP,
            ThreadFailure::OutOfRange {
                what: "diameter",
                value: diameter_in,
                above: D_MIN - 1e-9,
                up_to: D_MAX + 1e-9,
            },
        )
    })?;
    let tpi = Tpi::from_f64(tpi).ok_or_else(|| {
        SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the threads per inch are not one of the handbook's preferred pitches (20, 16, 12, 10, 8, 6, 5, 4, 3, 2.5, 2, 1.5, 1.25, 1)",
            },
        )
    })?;
    Ok((range, tpi))
}

/// Which root limits: for an adequate wall beyond the roots (the handbook's general case), or for thin-walled
/// tubing (note to figure XIV.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Wall {
    /// 0.80803 p from the pitch diameter limit ([`ROOT_LIMIT_ADEQUATE_WALL`]).
    #[default]
    Adequate,
    /// 0.72542 p from the pitch diameter limit ([`ROOT_LIMIT_THIN_WALL`]).
    ThinTubing,
}

impl Wall {
    /// The factor of the pitch between a pitch diameter limit and the root limit.
    pub const fn root_factor(self) -> f64 {
        match self {
            Wall::Adequate => ROOT_LIMIT_ADEQUATE_WALL,
            Wall::ThinTubing => ROOT_LIMIT_THIN_WALL,
        }
    }
}

/// The limits of size of one class and side of an inch buttress thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassLimits {
    /// The class.
    pub class: Class,
    /// The side.
    pub side: Side,
    /// The six limits, inches, each to four places (a tie going up, `numlib.r4`). Both sides have all six.
    pub limits: Limits,
    /// The tolerances and the allowance they are built from. The allowance is taken off the external thread;
    /// the internal thread starts at basic.
    pub tolerances: Tolerances,
    /// `table` or `formula` (the limits file's column `tolerances_from`): see [`Tolerances::provenance`].
    pub provenance: Provenance,
}

impl ClassLimits {
    /// The allowance G on the external thread.
    pub const fn allowance(&self) -> f64 {
        self.tolerances.allowance
    }

    /// The printed cells taken as printed in these limits ([`KEPT_AS_PRINTED`]): the pitch diameter tolerance,
    /// the allowance, or both.
    pub fn kept_as_printed(&self) -> Vec<&'static PrintedCell> {
        let mut out = Vec::new();
        for v in [
            self.tolerances.pitch_diameter_from,
            self.tolerances.allowance_from,
        ] {
            if let TableValue::KeptAsPrinted(k) = v {
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }

    /// The misprint not followed in these limits ([`MISPRINTS_NOT_FOLLOWED`]), if any.
    pub fn misprint_not_followed(&self) -> Option<&'static PrintedCell> {
        match self.tolerances.pitch_diameter_from {
            TableValue::MisprintNotFollowed(m) => Some(m),
            _ => None,
        }
    }
}

/// The limits of size of an inch buttress thread of any diameter from 1/2 to 24 in and a preferred pitch, for an
/// adequate wall (`build_limits.buttress_limits`). See [`limits_with`].
pub fn limits(diameter_in: f64, tpi: f64, class: Class, side: Side) -> crate::Result<ClassLimits> {
    limits_with(diameter_in, tpi, class, side, Wall::Adequate)
}

/// The limits of size of an inch buttress thread (handbook sec. XIV, figure XIV.1 and par. 6 and 7), inches:
///
/// - external: major D - G to D - G - crest tolerance; pitch D - h - G to that less the pitch diameter
///   tolerance; minor at most D - 1.32542 p - G, at least the smallest pitch diameter less the root factor times p;
/// - internal: major at least D + 0.12542 p, at most the largest pitch diameter plus the root factor times p;
///   pitch D - h to that plus the pitch diameter tolerance; minor D - 2h to that plus the crest tolerance.
///
/// The diameter must lie from 1/2 to 24 in (1e-9 in of slack), the threads per inch must be one of the preferred
/// list exactly. Each limit is rounded to four places, a tie going up, as the database does.
///
/// Refused with [`ThreadFailure::Invalid`]: a pitch [`inch_basic`] refuses for the diameter (the basic minor
/// diameter of the external thread, D - 1.32542 p, would not be above zero), so the limits and the basic dimensions
/// agree on what is a thread; and any result that is not a thread ([`Limits::checked_as_thread`]: a limit not above
/// zero, or diameters out of order), which a coarse pitch on a small diameter gives (from 2.5 threads per inch on a
/// 1/2 in diameter, for example, where the handbook suggests 20 to 12).
pub fn limits_with(
    diameter_in: f64,
    tpi: f64,
    class: Class,
    side: Side,
    wall: Wall,
) -> crate::Result<ClassLimits> {
    let t = tolerances(diameter_in, tpi, class)?;
    inch_basic(diameter_in, tpi)?;
    let d = diameter_in;
    let p = 1.0 / tpi;
    let g = t.allowance;
    let h = ENGAGEMENT_HEIGHT * p;
    let root = wall.root_factor() * p;
    let fail = || {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "limit of size",
            },
        )
    };
    let r = |x: f64| r4(x).ok_or_else(fail);
    let limits = match side {
        Side::External => Limits {
            major_max: Some(r(d - g)?),
            major_min: Some(r(d - g - t.crest)?),
            pitch_max: Some(r(d - h - g)?),
            pitch_min: Some(r(d - h - g - t.pitch_diameter)?),
            minor_max: Some(r(d - EXTERNAL_MINOR_FACTOR * p - g)?),
            minor_min: Some(r(d - h - g - t.pitch_diameter - root)?),
        },
        Side::Internal => Limits {
            major_max: Some(r(d - h + t.pitch_diameter + root)?),
            major_min: Some(r(d + INTERNAL_MAJOR_FACTOR * p)?),
            pitch_max: Some(r(d - h + t.pitch_diameter)?),
            pitch_min: Some(r(d - h)?),
            minor_max: Some(r(d - 2.0 * h + t.crest)?),
            minor_min: Some(r(d - 2.0 * h)?),
        },
    };
    Ok(ClassLimits {
        class,
        side,
        limits: limits.checked_as_thread()?,
        tolerances: t,
        provenance: t.provenance(),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Basic dimensions
// ---------------------------------------------------------------------------------------------------------------

/// The basic dimensions of a buttress thread, before any allowance: inches for the inch thread, millimetres for
/// the metric one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// The nominal major diameter (of the external thread).
    pub major: f64,
    /// The pitch.
    pub pitch: f64,
    /// The basic pitch diameter: D - 0.6 p (inch), d - 0.75 P (metric).
    pub pitch_diameter: f64,
    /// The minor diameter of the external thread (its root): D - 1.32542 p (inch), d - 2 x 0.86777 P (metric).
    pub minor_external: f64,
    /// The minor diameter of the internal thread: D - 1.2 p (inch), d - 1.5 P (metric).
    pub minor_internal: f64,
    /// The major diameter of the internal thread: D + 0.12542 p (inch); `None` for the metric thread, whose
    /// sources here give none.
    pub major_internal: Option<f64>,
    /// The height of the thread of the external member: 0.66271 p (inch), 0.86777 P (metric).
    pub thread_height: f64,
}

/// The basic dimensions of an inch buttress thread of any diameter and pitch, inches (`build_all.buttress_7_45`).
/// The diameter must lie above 0 and up to 1000 in, the threads per inch above 0 and up to 1000, and the minor
/// diameter must stay positive.
///
/// `inch_basic` accepts more than [`limits`] does on the external side: it has no class, so it subtracts no
/// allowance. Where the pitch is coarse for the diameter (about 2.5 threads per inch from about 0.53 in), the
/// basic dimensions and the internal limits are given while the external limits are refused, because the
/// allowance takes the external minor diameter to zero or below. The other way always holds: every pair
/// [`limits`] accepts, `inch_basic` accepts too. This is the same relation as [`crate::threads::unified::basic`] to
/// [`crate::threads::unified::limits`].
pub fn inch_basic(diameter_in: f64, tpi: f64) -> crate::Result<Basic> {
    let d = crate::threads::types::checked_in_range("diameter", diameter_in, 0.0, 1000.0)?;
    let n = crate::threads::types::checked_in_range("threads per inch", tpi, 0.0, 1000.0)?;
    let p = 1.0 / n;
    let minor_external = d - EXTERNAL_MINOR_FACTOR * p;
    if minor_external.is_nan() || minor_external <= 0.0 {
        return Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the pitch is too coarse for the diameter",
            },
        ));
    }
    let basic = Basic {
        major: d,
        pitch: p,
        pitch_diameter: d - ENGAGEMENT_HEIGHT * p,
        minor_external,
        minor_internal: d - 2.0 * ENGAGEMENT_HEIGHT * p,
        major_internal: Some(d + INTERNAL_MAJOR_FACTOR * p),
        thread_height: THREAD_HEIGHT * p,
    };
    in_order(basic)
}

/// The basic dimensions of a metric buttress thread of any diameter and pitch, millimetres
/// (`build_all.buttress_3_30`). The diameter must lie above 0 and up to 10000 mm, the pitch above 0 and up to the
/// diameter, and the root diameter must stay positive. [`ThreadFailure::Invalid`] also where the pitch is so fine
/// beside the diameter (below about 1e-16 of it) that the minor, pitch and major diameters would not be strictly in
/// order ([`crate::threads::types::checked_basic_in_order`]).
pub fn metric_basic(diameter_mm: f64, pitch_mm: f64) -> crate::Result<Basic> {
    let d = crate::threads::types::checked_in_range("diameter", diameter_mm, 0.0, 10000.0)?;
    let p = crate::threads::types::checked_in_range("pitch", pitch_mm, 0.0, d)?;
    let minor_external = d - 2.0 * METRIC_ROOT_DEPTH * p;
    if minor_external.is_nan() || minor_external <= 0.0 {
        return Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the pitch is too coarse for the diameter",
            },
        ));
    }
    let basic = Basic {
        major: d,
        pitch: p,
        pitch_diameter: d - METRIC_PITCH_DIAMETER_FACTOR * p,
        minor_external,
        minor_internal: d - METRIC_INTERNAL_MINOR_FACTOR * p,
        major_internal: None,
        thread_height: METRIC_ROOT_DEPTH * p,
    };
    in_order(basic)
}

/// `basic` when its diameters are strictly in order and above zero ([`crate::threads::types::checked_basic_in_order`]).
fn in_order(basic: Basic) -> crate::Result<Basic> {
    crate::threads::types::checked_basic_in_order(
        [basic.minor_external, basic.minor_internal],
        basic.pitch_diameter,
        basic.major,
        basic.major_internal,
    )?;
    Ok(basic)
}

// ---------------------------------------------------------------------------------------------------------------
// Threads
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Inch { size: u32, tpi: Tpi },
    Metric { diameter: u16, pitch: Pitch },
}

/// One buttress thread: an inch thread (a diameter in ten-thousandths of an inch and a preferred pitch) or a
/// metric thread of the series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Thread {
    kind: Kind,
}

impl Thread {
    /// An inch buttress thread of this nominal diameter (ten-thousandths of an inch, 5000 to 240000) and a
    /// preferred pitch. Any diameter of the handbook's range is a thread; [`Thread::in_series`] says whether it
    /// is one of the preferred diameters with a suggested pitch.
    pub fn inch(ten_thousandths: u32, tpi: Tpi) -> Option<Thread> {
        (5000..=240_000)
            .contains(&ten_thousandths)
            .then_some(Thread {
                kind: Kind::Inch {
                    size: ten_thousandths,
                    tpi,
                },
            })
    }

    /// The metric buttress thread of this diameter (millimetres) and pitch, if [`Series::Metric`] has it.
    pub fn metric(diameter_mm: u16, pitch: Pitch) -> Option<Thread> {
        is_metric_pair(diameter_mm, pitch).then_some(Thread {
            kind: Kind::Metric {
                diameter: diameter_mm,
                pitch,
            },
        })
    }

    /// The thread a designation names, in any case. Inch: the size as a fraction with a hyphen or a space
    /// (`1-1/8`, `1 1/8`) or as a decimal (`1.125`, `2.080`), a hyphen, the threads per inch (`16`, `2.5`, `2 1/2`,
    /// `1.25`), and `BUTT`, `N BUTT`, `PUSH-BUTT` or `PULL-BUTT` (`1-1/8-16 BUTT`, `2.080-4 N BUTT`). Metric: `S`,
    /// the diameter, `x`, the pitch (`S10x2`, `S 180 x 32`).
    pub fn from_designation(text: &str) -> crate::Result<Thread> {
        let not_found = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "buttress thread of that designation",
                },
            )
        };
        let upper = text.trim().to_ascii_uppercase();
        if upper.len() > 40 {
            return Err(not_found());
        }
        if let Some(rest) = upper.strip_prefix('S') {
            let (d, p) = rest.split_once('X').ok_or_else(not_found)?;
            let d: u16 = d.trim().parse().map_err(|_| not_found())?;
            let p = parse_mm(p.trim())
                .and_then(Pitch::from_um)
                .ok_or_else(not_found)?;
            return Thread::metric(d, p).ok_or_else(not_found);
        }
        let head = ["PUSH-BUTT", "PULL-BUTT", "N BUTT", "BUTT"]
            .iter()
            .find_map(|s| upper.strip_suffix(s))
            .ok_or_else(not_found)?
            .trim();
        let (size, tpi) = split_size_tpi(head).ok_or_else(not_found)?;
        let size = parse_inch(size).ok_or_else(not_found)?;
        let tpi = parse_tpi(tpi)
            .and_then(Tpi::from_quarters)
            .ok_or_else(not_found)?;
        Thread::inch(size, tpi).ok_or_else(not_found)
    }

    /// The series: [`Series::Inch`] for every inch thread, [`Series::Metric`] for the metric ones.
    pub const fn series(self) -> Series {
        match self.kind {
            Kind::Inch { .. } => Series::Inch,
            Kind::Metric { .. } => Series::Metric,
        }
    }

    /// Whether the thread is in its series' list: for an inch thread, a preferred diameter with a pitch the
    /// handbook suggests for it; a metric thread always is.
    pub fn in_series(self) -> bool {
        match self.kind {
            Kind::Inch { size, tpi } => {
                size % SIXTEENTH == 0
                    && u16::try_from(size / SIXTEENTH)
                        .is_ok_and(|s| PREFERRED_DIAMETERS_SIXTEENTHS.contains(&s))
                    && is_suggested(self.major_diameter(), tpi)
            }
            Kind::Metric { .. } => true,
        }
    }

    /// The nominal major diameter, in the unit of the thread (inches, or millimetres for the metric thread).
    pub fn major_diameter(self) -> f64 {
        match self.kind {
            Kind::Inch { size, .. } => f64::from(size) / 10000.0,
            Kind::Metric { diameter, .. } => f64::from(diameter),
        }
    }

    /// The nominal diameter of an inch thread in ten-thousandths of an inch.
    pub const fn ten_thousandths(self) -> Option<u32> {
        match self.kind {
            Kind::Inch { size, .. } => Some(size),
            Kind::Metric { .. } => None,
        }
    }

    /// The pitch of an inch thread.
    pub const fn tpi(self) -> Option<Tpi> {
        match self.kind {
            Kind::Inch { tpi, .. } => Some(tpi),
            Kind::Metric { .. } => None,
        }
    }

    /// The pitch of a metric thread.
    pub const fn metric_pitch(self) -> Option<Pitch> {
        match self.kind {
            Kind::Inch { .. } => None,
            Kind::Metric { pitch, .. } => Some(pitch),
        }
    }

    /// The nominal size as the designation writes it: `1/2`, `1-1/8`, `24`, `2.080` (inch); `180` (metric).
    pub fn nominal(self) -> String {
        match self.kind {
            Kind::Inch { size, .. } => {
                inch_fraction_label(size, "-").unwrap_or_else(|| inch_decimal_label(size, 3))
            }
            Kind::Metric { diameter, .. } => diameter.to_string(),
        }
    }

    /// The designation: `1-1/8-16 BUTT`, `7-2.5 BUTT` (inch, as the database writes the handbook's sizes; the
    /// handbook itself writes `N BUTT` with an arrow for push or pull and the class, in the thread designations after the worked example, page 32), `S10x2`
    /// (metric).
    pub fn designation(self) -> String {
        match self.kind {
            Kind::Inch { tpi, .. } => format!("{}-{} BUTT", self.nominal(), tpi.label()),
            Kind::Metric { diameter, pitch } => format!("S{diameter}x{}", pitch.label()),
        }
    }

    /// The classes: 1, 2 and 3 for an inch thread; none for a metric thread (no free source gives its limits).
    pub fn classes(self) -> Vec<Class> {
        match self.kind {
            Kind::Inch { .. } => Class::ALL.to_vec(),
            Kind::Metric { .. } => Vec::new(),
        }
    }

    /// The basic dimensions (inches or millimetres).
    pub fn basic(self) -> crate::Result<Basic> {
        match self.kind {
            Kind::Inch { tpi, .. } => inch_basic(self.major_diameter(), tpi.value()),
            Kind::Metric { pitch, .. } => metric_basic(self.major_diameter(), pitch.mm()),
        }
    }

    /// The limits of size of a class and side, for an adequate wall. A metric thread has none.
    pub fn limits(self, class: Class, side: Side) -> crate::Result<ClassLimits> {
        self.limits_with(class, side, Wall::Adequate)
    }

    /// The limits of size of a class and side with the root limits for the wall given.
    pub fn limits_with(self, class: Class, side: Side, wall: Wall) -> crate::Result<ClassLimits> {
        match self.kind {
            Kind::Inch { tpi, .. } => {
                limits_with(self.major_diameter(), tpi.value(), class, side, wall)
            }
            Kind::Metric { .. } => Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "limits of a metric buttress thread (no free source gives them)",
                },
            )),
        }
    }
}

impl fmt::Display for Thread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.designation())
    }
}

/// The inch thread of the series ([`Series::Inch`]) with this diameter (inches) and threads per inch. The
/// diameter must be the size within 1e-9 in, the threads per inch the preferred pitch exactly.
pub fn find(diameter_in: f64, tpi: f64) -> crate::Result<Thread> {
    let not_found = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "inch buttress thread of the preferred list",
            },
        )
    };
    let (_, tpi) = checked(diameter_in, tpi)?;
    let n = (diameter_in * 10000.0).round();
    if (diameter_in - n / 10000.0).abs() > 1e-9 || !(5000.0..=240_000.0).contains(&n) {
        return Err(not_found());
    }
    let t = Thread::inch(n as u32, tpi).ok_or_else(not_found)?; // n is a whole number in range, checked above
    t.in_series().then_some(t).ok_or_else(not_found)
}

/// The metric thread of the series ([`Series::Metric`]) with this diameter and pitch (millimetres). The diameter
/// must be a whole number of millimetres within 1e-9 mm, the pitch a pitch of ISO 2902 within 1e-9 mm.
pub fn find_metric(diameter_mm: f64, pitch_mm: f64) -> crate::Result<Thread> {
    let not_found = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "metric buttress thread of the series",
            },
        )
    };
    let d = crate::threads::types::checked_in_range("diameter", diameter_mm, 0.0, 10000.0)?;
    crate::threads::types::checked_in_range("pitch", pitch_mm, 0.0, 10000.0)?;
    let n = d.round();
    if (d - n).abs() > 1e-9 || n > f64::from(u16::MAX) {
        return Err(not_found());
    }
    let pitch = Pitch::from_mm(pitch_mm).ok_or_else(not_found)?;
    Thread::metric(n as u16, pitch).ok_or_else(not_found) // n is a whole number from 0 to u16::MAX, checked above
}

/// Every thread of both series.
pub fn all_threads() -> Vec<Thread> {
    Series::ALL.iter().flat_map(|s| s.threads()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Spelling
// ---------------------------------------------------------------------------------------------------------------

/// Splits `1-1/8-16` or `1 1/8-2 1/2` at the hyphen before the threads per inch.
fn split_size_tpi(head: &str) -> Option<(&str, &str)> {
    let (size, tpi) = head.rsplit_once('-')?;
    // `1-1/8-2-1/2` is not accepted; `2 1/2` threads per inch is written with a space.
    Some((size.trim(), tpi.trim()))
}

/// A number with at most `places` decimals in units of 10^-places: `2.080` -> 20800 for four places.
fn parse_decimal(text: &str, places: u32) -> Option<u32> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if (whole.is_empty() && frac.is_empty()) || frac.len() > places as usize || whole.len() > 6 {
        return None;
    }
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let w: u32 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut f: u32 = 0;
    for b in frac
        .bytes()
        .chain(core::iter::repeat(b'0'))
        .take(places as usize)
    {
        f = f
            .checked_mul(10)?
            .checked_add(u32::from(b.checked_sub(b'0')?))?;
    }
    w.checked_mul(10u32.checked_pow(places)?)?.checked_add(f)
}

/// An inch size in ten-thousandths.
fn parse_inch(text: &str) -> Option<u32> {
    if text.contains('/') {
        parse_fraction(text, 10000)
    } else {
        parse_decimal(text, 4)
    }
}

/// Threads per inch in quarters: `16`, `2.5`, `2 1/2`, `1.25`.
fn parse_tpi(text: &str) -> Option<u16> {
    let q = if text.contains('/') {
        parse_fraction(text, 4)?
    } else {
        let hundredths = parse_decimal(text, 2)?;
        if hundredths % 25 != 0 {
            return None;
        }
        hundredths / 25
    };
    u16::try_from(q).ok()
}

/// A length in millimetres in micrometres: `2`, `1.5`.
fn parse_mm(text: &str) -> Option<u32> {
    parse_decimal(text, 3)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::math::det;

    /// RULES.md `series_buttress_inch`: the R20 numbers from 0.5 to 25 in, each rounded to the nearest multiple of
    /// a step that is 1/16 in below 3/4 in and doubles at 3/4 in and at every doubling after, ties rounded down
    /// (`rule_series.butt_diameters`). Worked in units of 1/16000 in, exactly.
    #[test]
    fn r20_rule_gives_the_preferred_diameters() {
        const R20: [u64; 20] = [
            100, 112, 125, 140, 160, 180, 200, 224, 250, 280, 315, 355, 400, 450, 500, 560, 630,
            710, 800, 900,
        ];
        let mut out: Vec<u64> = Vec::new();
        for k in 0..3u32 {
            for r in R20 {
                let x = r * 10u64.pow(k) * 16; // r/100 * 10^(k-1) in, in 1/16000 in
                if !(8000..=400_000).contains(&x) {
                    continue;
                }
                let (mut step, mut t) = (1000u64, 12000u64);
                while x >= t {
                    step *= 2;
                    t *= 2;
                }
                let lo = x / step * step;
                let v = if x - lo <= lo + step - x {
                    lo
                } else {
                    lo + step
                };
                if !out.contains(&v) {
                    out.push(v);
                }
            }
        }
        out.sort_unstable();
        let want: Vec<u64> = PREFERRED_DIAMETERS_SIXTEENTHS
            .iter()
            .map(|&s| u64::from(s) * 1000)
            .collect();
        assert_eq!(out, want);
    }

    /// RULES.md `series_buttress_inch`: the R10 numbers from 1 to 20, rounded down to a whole number from 3 up and
    /// to a quarter below 3.
    #[test]
    fn r10_rule_gives_the_preferred_pitches() {
        const R10: [u32; 10] = [100, 125, 160, 200, 250, 315, 400, 500, 630, 800];
        let mut out = Vec::new();
        for k in 0..2u32 {
            for r in R10 {
                let v = r * 10u32.pow(k); // hundredths of threads per inch
                if !(100..=2000).contains(&v) {
                    continue;
                }
                let q = if v >= 300 { v / 100 * 4 } else { v / 25 };
                out.push(u16::try_from(q).unwrap());
            }
        }
        out.sort_unstable_by(|a, b| b.cmp(a));
        out.dedup();
        assert_eq!(out, TPI_QUARTERS);
    }

    #[test]
    fn suggested_pitches_are_the_class_2_cells() {
        assert_eq!(SUGGESTED_PITCHES, PRINTED_CELLS[Class::C2.index()]);
        // every class prints only cells the class 2 table prints (`h28_power.main` asserts the same)
        for c in Class::ALL {
            for i in 0..9 {
                for t in Tpi::ALL {
                    if is_printed(c, i, t) {
                        assert!(is_printed(Class::C2, i, t));
                    }
                }
            }
        }
    }

    /// Each diameter increment is 0.002 times the cube root of its range's mean diameter, and each pitch increment
    /// 0.0173 sqrt(p), to half a unit (0.51 for the pitch) as `h28_power.main` checks.
    #[test]
    fn increments_are_the_formula() {
        for i in 0..9 {
            let v = diameter_increment(i).unwrap();
            let lo = f64::from(RANGE_BOUNDS_SIXTEENTHS[i]) / 16.0;
            let hi = f64::from(RANGE_BOUNDS_SIXTEENTHS[i + 1]) / 16.0;
            let x = 0.002 * det::cbrt((lo + hi) / 2.0) * 1e5;
            assert!((x - f64::from(v)).abs() <= 0.5, "range {i}: {x}");
        }
        assert_eq!(diameter_increment(9), None);
        for t in Tpi::ALL {
            let v = pitch_increment(t).unwrap();
            let x = 0.0173 * (1.0 / t.value()).sqrt() * 1e5;
            assert!((x - f64::from(v)).abs() <= 0.51, "{t}: {x}");
        }
    }

    /// The kept cells are one unit from the formula; the misprint is the class 2 value of its cell.
    #[test]
    fn named_cells() {
        for k in KEPT_AS_PRINTED {
            let f = k.formula_units().unwrap();
            assert_eq!(f.abs_diff(u32::from(k.printed_units)), 1, "{}", k.why);
            assert!(is_printed(
                k.class,
                usize::from(k.range),
                Tpi::from_quarters(k.tpi_quarters).unwrap()
            ));
            assert_eq!(format!("{:.4}", k.printed_in()), k.printed);
        }
        let m = MISPRINTS_NOT_FOLLOWED[0];
        let t = Tpi::from_quarters(m.tpi_quarters).unwrap();
        assert_eq!(
            formula_units(0, t, Class::C2),
            Some(u32::from(m.printed_units))
        );
        assert_eq!(m.formula_units(), Some(100));
    }

    #[test]
    fn labels() {
        assert_eq!(inch_fraction_label(11250, "-").unwrap(), "1-1/8");
        assert_eq!(inch_decimal_label(20800, 3), "2.080");
        assert_eq!(Tpi::from_quarters(5).unwrap().label(), "1.25");
        assert_eq!(oracle::tpi_g(Tpi::from_quarters(10).unwrap()), "2.5");
        assert_eq!(parse_tpi("2 1/2"), Some(10));
        assert_eq!(parse_tpi("1.25"), Some(5));
        assert_eq!(parse_tpi("1.3"), None);
    }
}
