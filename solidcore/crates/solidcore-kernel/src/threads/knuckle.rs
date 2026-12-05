//! Knuckle threads (Rd, DIN 405): the size list in its two series and the basic dimensions.
//!
//! The knuckle thread is a round thread: crest and root are arcs, the flanks meet at 30 degrees, and the pitch is
//! given in threads per inch on a metric nominal diameter (`Rd 40 x 1/6` is 40 mm with 6 threads per inch).
//!
//! # What this rests on
//!
//! No free primary source exists for this family. DIN 405 itself was never read. The database holds one gauge
//! maker's chart of 64 sizes (ring-plug-thread-gages.com), and every rule here was inferred from its numbers
//! (`rule_noformula.py`, RULES.md `noformula_din405_sizes` and `noformula_din405_chart`). The result says so:
//! [`Thread::standing`] and [`Basic::standing`] give a [`Standing`] whose [`Basis`] is
//! [`Basis::InferredFromTheNumbers`] for the sizes and for the dimensions.
//!
//! # Classes
//!
//! None. The chart prints limits for classes 6h, 7h, 7H and 6H, but the database gives them no limits file and the
//! tolerances are only differences of one chart's printed limits (RULES.md `noformula_din405_tolerances`), so this
//! module offers no tolerance class: [`Class`] has no values, [`Thread::classes`] is empty, and
//! [`Thread::limits`] cannot be called.
//!
//! # Sizes
//!
//! The chart's 64 sizes in two series ([`Series::One`], 40 sizes, and [`Series::Two`], 24 sizes, which the chart
//! marks with a dagger and says to avoid in new designs), by the band rule of [`SERIES_1_RUNS`] and
//! [`SERIES_2_RUNS`]. Two of them, Rd 14 x 1/8 and Rd 135 x 1/4, are sizes here although the database's catalogue
//! holds them out: the chart printed another size's pitch diameter for each (14 - 1.27 = 12.73, the value of 10
//! threads per inch, for Rd 14; Rd 125's 121.825 for Rd 135). That is a misprint of a cell, not a missing size, so
//! the size rule keeps both and their dimensions come from the same rule as every other size.
//!
//! Numbers are millimetres.

use core::fmt;

use crate::threads::types::{checked_in_range, Limits, Side};
pub use crate::threads::types::{Basis, Standing};
use crate::threads::ThreadFailure;
use crate::SolidError;

/// The operation the failures of this module name.
const OP: &str = "threads::knuckle";

/// The standing of every knuckle thread: sizes and dimensions inferred from one gauge maker's chart.
pub const STANDING: Standing = Standing {
    sizes: Basis::InferredFromTheNumbers,
    dimensions: Some(Basis::InferredFromTheNumbers),
    sources: "one gauge maker's chart (ring-plug-thread-gages.com); DIN 405 itself was not read",
};

// ---------------------------------------------------------------------------------------------------------------
// The form
// ---------------------------------------------------------------------------------------------------------------

/// The angle between the flanks, degrees. `raw/round_edison.json`, profile: "the source states the flank angle is
/// 30 degrees; the source page labels it 'flank angle' and this file records it as `included_angle_deg` 30".
pub const INCLUDED_ANGLE_DEGREES: f64 = 30.0;

/// The pitch diameter is d - 0.5 P (`build_all.round_din405`; RULES.md `noformula_din405_chart`: "d2 = d -
/// round(P/2)", inferred from the chart).
pub const PITCH_DIAMETER_FACTOR: f64 = 0.5;

/// The root (minor) diameter of the external thread is d - P (`build_all.round_din405`; `noformula_din405_chart`:
/// "d3 = d - round(P)").
pub const ROOT_DIAMETER_FACTOR: f64 = 1.0;

/// The minor diameter of the internal thread is d - 0.9 P (`build_all.round_din405`; `noformula_din405_chart`:
/// "D1 = d - round(0.9 P)").
pub const MINOR_INTERNAL_FACTOR: f64 = 0.9;

/// The major diameter of the internal thread is d + 0.1 P (`build_all.round_din405`; `noformula_din405_chart`:
/// "D4 = d + round(P/10)").
pub const MAJOR_INTERNAL_FACTOR: f64 = 0.1;

// ---------------------------------------------------------------------------------------------------------------
// The series
// ---------------------------------------------------------------------------------------------------------------

/// A run of diameters, millimetres: from `from` to `to` in steps of `by`; where `last_digits` is not empty, only
/// the diameters of the run whose last digit is one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The first diameter of the run.
    pub from: u16,
    /// The last diameter the run may reach.
    pub to: u16,
    /// The step.
    pub by: u16,
    /// The last digits the run keeps; empty for every step.
    pub last_digits: &'static [u16],
}

impl Run {
    /// Whether the run holds the diameter.
    pub fn holds(&self, d: u16) -> bool {
        if self.by == 0
            || d < self.from
            || d > self.to
            || (d - self.from).checked_rem(self.by) != Some(0)
        {
            return false;
        }
        self.last_digits.is_empty() || self.last_digits.contains(&(d % 10))
    }
}

/// Series 1, the chart's rows without a dagger: 8 to 12 mm in steps of 1, 14 to 32 in steps of 2, 36 to 52 in
/// steps of 4, 55 to 100 in steps of 5, 110 to 200 in steps of 10 (RULES.md `noformula_din405_sizes`, inferred from
/// the numbers; `rule_noformula.rd_series`). 40 sizes, the count of the gauge maker's spec page ("40 in Series 1",
/// `raw/round_edison.json`, uncertain).
pub const SERIES_1_RUNS: [Run; 5] = [
    Run {
        from: 8,
        to: 12,
        by: 1,
        last_digits: &[],
    },
    Run {
        from: 14,
        to: 32,
        by: 2,
        last_digits: &[],
    },
    Run {
        from: 36,
        to: 52,
        by: 4,
        last_digits: &[],
    },
    Run {
        from: 55,
        to: 100,
        by: 5,
        last_digits: &[],
    },
    Run {
        from: 110,
        to: 200,
        by: 10,
        last_digits: &[],
    },
];

/// Series 2, the chart's rows with a dagger: 34 to 50 mm in steps of 4; from 56 to 99 every diameter ending in 2 or
/// 8; 105 to 195 in steps of 10 (RULES.md `noformula_din405_sizes`; `rule_noformula.rd_series`). 24 sizes; the spec
/// page says 23, and which row is the extra one is open (PROBLEMS.md, `round_edison`: "DIN 405 Series 2 count").
pub const SERIES_2_RUNS: [Run; 3] = [
    Run {
        from: 34,
        to: 50,
        by: 4,
        last_digits: &[],
    },
    Run {
        from: 56,
        to: 99,
        by: 1,
        last_digits: &[2, 8],
    },
    Run {
        from: 105,
        to: 195,
        by: 10,
        last_digits: &[],
    },
];

/// Threads per inch by diameter band: (from diameter in mm, threads per inch). 10 for 8 to 12 mm, 8 for 14 to 38,
/// 6 for 40 to 100, 4 for 105 to 200 (RULES.md `noformula_din405_chart`; `rule_noformula.rd_tpi`). The pitch is
/// 25.4 / n mm: 1/10, 1/8, 1/6 and 1/4 in.
pub const TPI_BANDS: [(u16, u8); 4] = [(8, 10), (14, 8), (40, 6), (105, 4)];

/// The threads per inch of the band that holds a diameter; `None` below 8 mm.
pub fn band_tpi(d_mm: u16) -> Option<u8> {
    let mut v = None;
    for &(from, tpi) in &TPI_BANDS {
        if d_mm >= from {
            v = Some(tpi);
        }
    }
    v
}

/// The two series of DIN 405 as the chart marks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Series {
    /// Series 1, the first choice (the chart's rows without a dagger).
    One,
    /// Series 2, to be avoided in new designs (the chart's rows with a dagger).
    Two,
}

impl Series {
    /// Every series.
    pub const ALL: [Series; 2] = [Series::One, Series::Two];

    /// The series' name: `series 1`, `series 2`.
    pub const fn name(self) -> &'static str {
        match self {
            Series::One => "series 1",
            Series::Two => "series 2",
        }
    }

    /// The series of a name: `series 1`, `Series 2`, `1`, `2` (case and spaces ignored).
    pub fn from_name(name: &str) -> Option<Series> {
        let squeezed: String = name
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        match squeezed.strip_prefix("series").unwrap_or(squeezed.as_str()) {
            "1" => Some(Series::One),
            "2" => Some(Series::Two),
            _ => None,
        }
    }

    /// The runs of diameters of the series.
    pub const fn runs(self) -> &'static [Run] {
        match self {
            Series::One => &SERIES_1_RUNS,
            Series::Two => &SERIES_2_RUNS,
        }
    }

    /// The threads of the series, by ascending diameter.
    pub fn threads(self) -> Vec<Thread> {
        all_threads()
            .into_iter()
            .filter(|t| t.series() == self)
            .collect()
    }
}

impl fmt::Display for Series {
    /// The series' name ([`Series::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The series that holds a diameter (whole millimetres), if one does.
pub fn series_of(d_mm: u16) -> Option<Series> {
    Series::ALL
        .into_iter()
        .find(|s| s.runs().iter().any(|r| r.holds(d_mm)))
}

/// Every knuckle thread of both series, by ascending diameter (64).
pub fn all_threads() -> Vec<Thread> {
    let mut out = Vec::new();
    for d in 0..=LARGEST_MM {
        if let Some(t) = Thread::new(d) {
            out.push(t);
        }
    }
    out
}

/// The largest diameter of either series, mm.
const LARGEST_MM: u16 = 200;

/// The sizes the catalogue holds out (`catalogue/rejected.csv`, grade X: "a publisher's printed pitch diameter
/// disagrees with the formula"), with the pitch diameter the chart printed, as text. Both are sizes of the chart and
/// of the library's size rule; only one cell of each is misprinted (RULES.md `noformula_din405_chart`):
/// - Rd 14 x 1/8: "it computed this row's pitch diameter with 10 threads per inch (14 - 1.27 = 12.73) and then used
///   the tolerances of 8 threads per inch";
/// - Rd 135 x 1/4: "These are Rd 125's values: a copy error in the chart" (121.825 where d - 3.175 gives 131.825).
///
/// (mm, the printed pitch diameter)
pub(crate) const HELD_OUT_OF_THE_CATALOGUE: [(u16, &str); 2] = [(14, "12.73"), (135, "121.825")];

/// Whether the catalogue holds the thread ([`HELD_OUT_OF_THE_CATALOGUE`]).
pub(crate) fn in_catalogue(t: Thread) -> bool {
    !HELD_OUT_OF_THE_CATALOGUE
        .iter()
        .any(|&(d, _)| d == t.diameter())
}

// ---------------------------------------------------------------------------------------------------------------
// Classes: none
// ---------------------------------------------------------------------------------------------------------------

/// The tolerance classes: none (see the module doc). The enum has no values, so no limits can be asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {}

impl Class {
    /// Every class: none.
    pub const ALL: [Class; 0] = [];

    /// The class's name (there is no class).
    pub const fn name(self) -> &'static str {
        match self {}
    }

    /// The class of a name: always `None`.
    pub fn from_name(_name: &str) -> Option<Class> {
        None
    }

    /// The side a class belongs to (there is no class).
    pub const fn side(self) -> Side {
        match self {}
    }
}

impl fmt::Display for Class {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {}
    }
}

/// Limits of a class. No value of it can be made, since there is no [`Class`]; it is here so that the family has
/// the shape of the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassLimits {
    /// The class.
    pub class: Class,
    /// The side.
    pub side: Side,
    /// The limits.
    pub limits: Limits,
}

// ---------------------------------------------------------------------------------------------------------------
// Threads
// ---------------------------------------------------------------------------------------------------------------

/// A knuckle thread of DIN 405 (as the chart lists it): a diameter of either series with the pitch of its band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Thread {
    diameter_mm: u16,
    /// The series and the threads per inch, found when the thread is made, so that a thread always has them.
    series: Series,
    tpi: u8,
}

/// The basic dimensions of a knuckle thread, millimetres, from the exact pitch 25.4 / n.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// The major diameter d of the external thread.
    pub major: f64,
    /// The pitch P = 25.4 / n.
    pub pitch: f64,
    /// Threads per inch n.
    pub tpi: u8,
    /// The pitch diameter d2 = D2 = d - 0.5 P.
    pub pitch_diameter: f64,
    /// The root (minor) diameter of the external thread d3 = d - P.
    pub root_diameter_external: f64,
    /// The minor diameter of the internal thread D1 = d - 0.9 P.
    pub minor_diameter_internal: f64,
    /// The major diameter of the internal thread D4 = d + 0.1 P.
    pub major_diameter_internal: f64,
    /// How these numbers stand: inferred from one chart.
    pub standing: Standing,
}

/// The basic dimensions of a knuckle thread of any diameter (above 0, up to 1000 mm) and any whole number of
/// threads per inch, by the offsets the chart follows ([`PITCH_DIAMETER_FACTOR`] and the others). `Invalid` when the
/// pitch is not below the diameter's minor diameter (d - P must stay positive).
pub fn basic(d_mm: f64, tpi: u8) -> crate::Result<Basic> {
    let d = checked_in_range("diameter", d_mm, 0.0, 1000.0)?;
    if tpi == 0 {
        return Err(SolidError::new(
            OP,
            ThreadFailure::OutOfRange {
                what: "threads per inch",
                value: 0.0,
                above: 0.0,
                up_to: 255.0,
            },
        ));
    }
    let p = 25.4 / f64::from(tpi);
    let root = d - ROOT_DIAMETER_FACTOR * p;
    if root <= 0.0 {
        return Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the pitch is too coarse for the diameter: the root diameter would not be positive",
            },
        ));
    }
    Ok(Basic {
        major: d,
        pitch: p,
        tpi,
        pitch_diameter: d - PITCH_DIAMETER_FACTOR * p,
        root_diameter_external: root,
        minor_diameter_internal: d - MINOR_INTERNAL_FACTOR * p,
        major_diameter_internal: d + MAJOR_INTERNAL_FACTOR * p,
        standing: STANDING,
    })
}

/// The thread of both series with this diameter (millimetres) and threads per inch. The diameter must be within
/// 1e-9 mm of a whole millimetre of either series, and the threads per inch within 1e-9 of the band's (a size has
/// one pitch, so `find(40.0, 6.0)` finds Rd 40 x 1/6 and `find(40.0, 8.0)` finds nothing).
pub fn find(d_mm: f64, tpi: f64) -> crate::Result<Thread> {
    let d = checked_in_range("diameter", d_mm, 0.0, 1000.0)?;
    checked_in_range("threads per inch", tpi, 0.0, 1000.0)?;
    let missing = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "knuckle thread of DIN 405",
            },
        )
    };
    let whole = d.round();
    if (whole - d).abs() > 1e-9 {
        return Err(missing());
    }
    // 0 < d <= 1000, so the whole number fits a u16.
    let t = Thread::new(whole as u16).ok_or_else(missing)?;
    if (f64::from(t.tpi()) - tpi).abs() > 1e-9 {
        return Err(missing());
    }
    Ok(t)
}

impl Thread {
    /// The thread of this diameter (whole millimetres), if either series has it.
    pub fn new(d_mm: u16) -> Option<Thread> {
        Some(Thread {
            diameter_mm: d_mm,
            series: series_of(d_mm)?,
            tpi: band_tpi(d_mm)?,
        })
    }

    /// The thread a designation names: `Rd 40 x 1/6`, with any spacing and case (`RD40X1/6`), `×` for the `x`, or
    /// the diameter alone (`Rd 40`), since each size has one pitch. A pitch that is not the size's is not found.
    pub fn from_designation(text: &str) -> crate::Result<Thread> {
        let missing = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "knuckle thread of that designation",
                },
            )
        };
        let squeezed: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        let rest = squeezed.strip_prefix("rd").ok_or_else(missing)?;
        let (d, pitch) = match rest.split_once(['x', '×']) {
            Some((d, p)) => (d, Some(p)),
            None => (rest, None),
        };
        let d = small_number(d).ok_or_else(missing)?;
        let t = Thread::new(d).ok_or_else(missing)?;
        if let Some(p) = pitch {
            let n = small_number(p.strip_prefix("1/").ok_or_else(missing)?).ok_or_else(missing)?;
            if n != u16::from(t.tpi()) {
                return Err(missing());
            }
        }
        Ok(t)
    }

    /// The series.
    pub fn series(self) -> Series {
        self.series
    }

    /// The nominal diameter, whole millimetres.
    pub const fn diameter(self) -> u16 {
        self.diameter_mm
    }

    /// The nominal diameter, millimetres.
    pub fn diameter_mm(self) -> f64 {
        f64::from(self.diameter_mm)
    }

    /// Threads per inch.
    pub fn tpi(self) -> u8 {
        self.tpi
    }

    /// The pitch, millimetres: 25.4 / n.
    pub fn pitch_mm(self) -> f64 {
        25.4 / f64::from(self.tpi())
    }

    /// The designation as DIN 405 writes it: `Rd 40 x 1/6`.
    pub fn designation(self) -> String {
        format!("Rd {} x 1/{}", self.diameter_mm, self.tpi())
    }

    /// The tolerance classes: none (see the module doc).
    pub fn classes(self) -> Vec<Class> {
        Vec::new()
    }

    /// The limits of a class. There is no class, so this cannot be called.
    pub fn limits(self, class: Class) -> crate::Result<ClassLimits> {
        match class {}
    }

    /// The basic dimensions ([`basic`]).
    pub fn basic(self) -> crate::Result<Basic> {
        basic(self.diameter_mm(), self.tpi())
    }

    /// How the size and its dimensions stand ([`STANDING`]).
    pub const fn standing(self) -> Standing {
        STANDING
    }
}

impl fmt::Display for Thread {
    /// The designation ([`Thread::designation`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.designation())
    }
}

/// A whole number of one to three ASCII digits.
fn small_number(s: &str) -> Option<u16> {
    if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
pub(crate) mod oracle;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn sixty_four_sizes_forty_and_twenty_four() {
        assert_eq!(all_threads().len(), 64);
        assert_eq!(Series::One.threads().len(), 40);
        assert_eq!(Series::Two.threads().len(), 24);
    }

    #[test]
    fn the_series_do_not_overlap() {
        for d in 0..=u16::from(u8::MAX) {
            let n = Series::ALL
                .iter()
                .filter(|s| s.runs().iter().any(|r| r.holds(d)))
                .count();
            assert!(n <= 1, "{d}");
        }
    }
}
