//! Square threads: the sizes one encyclopedia table lists, with the pitch of each diameter.
//!
//! # What this rests on
//!
//! No standard gives sizes for the square thread. The database's 22 sizes, 22 to 100 mm, are one encyclopedia
//! table (en.wikipedia.org, "Square thread form"; `add_gap_families.py`). Its pitches turned out to be those of ISO
//! 2902's general plan for trapezoidal threads: each diameter takes the middle of the plan's three pitches (RULES.md
//! `noformula_square_pitches` and `series_square`, inferred from the numbers). This module takes the plan from
//! [`crate::threads::trapezoidal::plan_line`]; it holds only the range and the four diameters the table leaves out.
//! [`Thread::standing`] says the sizes are [`Basis::InferredFromTheNumbers`] and gives no basis for dimensions: the
//! database gives a square thread no dimension beyond its diameter and pitch.
//!
//! For a model, [`Thread::usual_depth_mm`] gives half the pitch, the depth one publisher calls usual (see its doc).
//! It is not a standard's value.
//!
//! # Classes
//!
//! None: [`Class`] has no values, [`Thread::classes`] is empty and [`Thread::limits`] cannot be called.
//!
//! Numbers are millimetres.

use core::fmt;

use crate::threads::trapezoidal::{self, Pitch};
use crate::threads::types::{checked_in_range, Limits, Side};
pub use crate::threads::types::{Basis, Standing};
use crate::threads::ThreadFailure;
use crate::SolidError;

/// The operation the failures of this module name.
const OP: &str = "threads::square";

/// The standing of every square thread: sizes inferred from one encyclopedia table; no dimensions.
pub const STANDING: Standing = Standing {
    sizes: Basis::InferredFromTheNumbers,
    dimensions: None,
    sources:
        "one encyclopedia table (en.wikipedia.org), its pitches matched to ISO 2902's general plan",
};

/// The diameters, millimetres: those of ISO 2902's general plan from 22 to 100 mm (RULES.md
/// `noformula_square_pitches`; `rule_noformula.SQUARE_RANGE`).
pub const RANGE_MM: (u16, u16) = (22, 100);

/// The plan's diameters in [`RANGE_MM`] that the table leaves out (`rule_noformula.SQUARE_LEFT_OUT`,
/// `rule_series.SQUARE_SKIP`; RULES.md `noformula_square_pitches`: "without 34, 38, 42 and 46" — "they are a plain
/// list").
pub const LEFT_OUT_MM: [u16; 4] = [34, 38, 42, 46];

/// The depth one publisher calls the usual standard depth of a square thread, as a fraction of the pitch: one half
/// (`raw/power_other.json`, notes: "Source 2 (Machinery's Handbook, p. 1009) gives the usual standard depth as half
/// the pitch"; the collector paraphrased the page, and no free source states it).
pub const USUAL_DEPTH_FACTOR: f64 = 0.5;

/// The one series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Series {
    /// The square threads of the encyclopedia table.
    Square,
}

impl Series {
    /// Every series.
    pub const ALL: [Series; 1] = [Series::Square];

    /// The series' name: `Square`.
    pub const fn name(self) -> &'static str {
        match self {
            Series::Square => "Square",
        }
    }

    /// The series of a name: `Square` (or `Sq`) in any case.
    pub fn from_name(name: &str) -> Option<Series> {
        let n = name.trim();
        (n.eq_ignore_ascii_case("square") || n.eq_ignore_ascii_case("sq")).then_some(Series::Square)
    }

    /// The 22 threads, by ascending diameter.
    pub fn threads(self) -> Vec<Thread> {
        trapezoidal::plan()
            .into_iter()
            .filter_map(|line| Thread::new(line.diameter_mm))
            .collect()
    }
}

impl fmt::Display for Series {
    /// The series' name ([`Series::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Classes: none
// ---------------------------------------------------------------------------------------------------------------

/// The tolerance classes: none (see the module doc). The enum has no values.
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

/// Limits of a class. No value of it can be made, since there is no [`Class`].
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

/// A square thread of the table: a diameter with the middle pitch of ISO 2902's plan line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Thread {
    diameter_mm: u16,
    pitch: Pitch,
}

/// What the database gives a square thread: its diameter and pitch, millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// The major diameter d.
    pub major: f64,
    /// The pitch P.
    pub pitch: f64,
    /// How these numbers stand.
    pub standing: Standing,
}

/// The thread of this diameter and pitch (millimetres): the diameter within 1e-9 mm of a whole millimetre of the
/// table, the pitch within 1e-9 mm of its pitch.
pub fn find(d_mm: f64, p_mm: f64) -> crate::Result<Thread> {
    let d = checked_in_range("diameter", d_mm, 0.0, 1000.0)?;
    let p = checked_in_range("pitch", p_mm, 0.0, 1000.0)?;
    let missing = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "square thread of the table",
            },
        )
    };
    let whole = d.round();
    if (whole - d).abs() > 1e-9 {
        return Err(missing());
    }
    // 0 < d <= 1000, so the whole number fits a u16.
    let t = Thread::new(whole as u16).ok_or_else(missing)?;
    if (t.pitch_mm() - p).abs() > 1e-9 {
        return Err(missing());
    }
    Ok(t)
}

impl Thread {
    /// The thread of this diameter (whole millimetres), if the table has it.
    pub fn new(d_mm: u16) -> Option<Thread> {
        if d_mm < RANGE_MM.0 || d_mm > RANGE_MM.1 || LEFT_OUT_MM.contains(&d_mm) {
            return None;
        }
        let line = trapezoidal::plan_line(d_mm)?;
        // RULES.md noformula_square_pitches: every plan line from 22 to 100 mm has three pitches; take the middle.
        if line.pitches().len() != 3 {
            return None;
        }
        Some(Thread {
            diameter_mm: d_mm,
            pitch: line.middle?,
        })
    }

    /// The thread a designation names: `Sq 22x5`, with any spacing and case, `×` for the `x`, or the diameter
    /// alone (`Sq 22`), since each size has one pitch. A pitch that is not the size's is not found.
    pub fn from_designation(text: &str) -> crate::Result<Thread> {
        let missing = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "square thread of that designation",
                },
            )
        };
        let squeezed: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        let rest = squeezed.strip_prefix("sq").ok_or_else(missing)?;
        let (d, p) = match rest.split_once(['x', '×']) {
            Some((d, p)) => (d, Some(p)),
            None => (rest, None),
        };
        let number = |s: &str| -> Option<u16> {
            if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        };
        let t = Thread::new(number(d).ok_or_else(missing)?).ok_or_else(missing)?;
        if let Some(p) = p {
            let p = number(p).ok_or_else(missing)?;
            if u32::from(p) * 1000 != t.pitch.um() {
                return Err(missing());
            }
        }
        Ok(t)
    }

    /// The series.
    pub const fn series(self) -> Series {
        Series::Square
    }

    /// The nominal diameter, whole millimetres.
    pub const fn diameter(self) -> u16 {
        self.diameter_mm
    }

    /// The nominal diameter, millimetres.
    pub fn diameter_mm(self) -> f64 {
        f64::from(self.diameter_mm)
    }

    /// The pitch, a pitch of ISO 2902's list.
    pub const fn pitch(self) -> Pitch {
        self.pitch
    }

    /// The pitch, millimetres.
    pub fn pitch_mm(self) -> f64 {
        self.pitch.mm()
    }

    /// The designation as the table's collection writes it: `Sq 22x5` (no standard gives one).
    pub fn designation(self) -> String {
        format!("Sq {}x{}", self.diameter_mm, self.pitch.label())
    }

    /// The tolerance classes: none.
    pub fn classes(self) -> Vec<Class> {
        Vec::new()
    }

    /// The limits of a class. There is no class, so this cannot be called.
    pub fn limits(self, class: Class) -> crate::Result<ClassLimits> {
        match class {}
    }

    /// The diameter and the pitch.
    pub fn basic(self) -> crate::Result<Basic> {
        Ok(Basic {
            major: self.diameter_mm(),
            pitch: self.pitch_mm(),
            standing: STANDING,
        })
    }

    /// Half the pitch ([`USUAL_DEPTH_FACTOR`]): the depth one publisher calls usual. Not a standard's value and not
    /// in the database's catalogue.
    pub fn usual_depth_mm(self) -> f64 {
        USUAL_DEPTH_FACTOR * self.pitch_mm()
    }

    /// How the size stands ([`STANDING`]).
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

#[cfg(test)]
pub(crate) mod oracle;
