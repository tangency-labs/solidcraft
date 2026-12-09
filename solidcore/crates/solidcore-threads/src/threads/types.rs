//! The vocabulary the thread families share: the side of a thread, limits of size, where a row's limits come
//! from ([`Provenance`]), the values a standard prints otherwise than its rule ([`KeptAsPrinted`],
//! [`KeptLimit`]), how a rule stands for the families that rest on publishers ([`Basis`], [`Standing`]), and the
//! checks every family makes of its numbers ([`checked_in_range`], [`checked_positive`],
//! [`checked_basic_in_order`], [`Limits::checked_as_thread`]). A failure is a [`crate::SolidError`] whose reason is
//! a [`ThreadFailure`], which the kernel's error module holds. (The row type the oracle tests compare is in the
//! test-only module `oracle`.)

use core::fmt;

use crate::error::threads::ThreadFailure;
use crate::threads::num::mm_as_written;
use crate::SolidError;

/// The operation a failure of this module names.
const OP: &str = "threads::types";

/// Which of the two mating threads: the screw (external) or the nut (internal). They order external first, as the
/// limits files list them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    /// The external thread (a screw, a bolt).
    External,
    /// The internal thread (a nut, a tapped hole).
    Internal,
}

impl fmt::Display for Side {
    /// `external` or `internal`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_csv())
    }
}

impl Side {
    /// The word the limits files write in their column `side`: `external` or `internal`.
    pub const fn as_csv(self) -> &'static str {
        match self {
            Side::External => "external",
            Side::Internal => "internal",
        }
    }
}

/// Limits of size: the largest and smallest major, pitch and minor diameter. A limit the standard does not give
/// for a side is `None`. Each family says in its docs which limits it gives for each side. For the unified family
/// an external thread has every limit but `minor_min`, and an internal thread every limit but `major_max`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    /// The largest major diameter.
    pub major_max: Option<f64>,
    /// The smallest major diameter.
    pub major_min: Option<f64>,
    /// The largest pitch diameter.
    pub pitch_max: Option<f64>,
    /// The smallest pitch diameter.
    pub pitch_min: Option<f64>,
    /// The largest minor diameter.
    pub minor_max: Option<f64>,
    /// The smallest minor diameter.
    pub minor_min: Option<f64>,
}

impl Limits {
    /// The six limits in the order of the limits files' columns, each with its column stem.
    pub fn named(&self) -> [(&'static str, Option<f64>); 6] {
        [
            ("major_max", self.major_max),
            ("major_min", self.major_min),
            ("pitch_max", self.pitch_max),
            ("pitch_min", self.pitch_min),
            ("minor_max", self.minor_max),
            ("minor_min", self.minor_min),
        ]
    }

    /// Whether these limits make a thread: `Ok` with the limits themselves when they do, else
    /// [`ThreadFailure::Invalid`] saying which rule they break. Every function of the thread module that gives
    /// limits of size checks its result with this last, so a result is a thread or an error, never a confident
    /// `Ok` for a size the construction does not reach.
    ///
    /// The rule, for the limits given (a limit a family does not give for a side is `None` and takes no part):
    ///
    /// 1. at least one limit is given, and every limit given is a finite number above zero;
    /// 2. no largest limit is below its smallest (a tolerance zone may not be negative);
    /// 3. the diameters are in order, minor below pitch below major: for each pair of them, every limit given of
    ///    the smaller diameter is below every limit given of the larger, so the zones do not touch. Where a family
    ///    gives no pitch diameter limit (or no major or minor), the pairs it does give are compared, the minor
    ///    with the major among them.
    ///
    /// The rule holds for every row of every limits file of the database, in inches and in millimetres, with no
    /// exception for any family. The limits families do not give are these: the unified, UNJ and STI families
    /// give no `minor_min` for an external thread and no `major_max` for an internal one; Whitworth gives no
    /// major diameter for the British form; the internal G thread no `major_max`; NPSF and NPSI only pitch
    /// diameters.
    pub fn checked_as_thread(self) -> crate::Result<Limits> {
        let invalid = |why: &'static str| SolidError::new(OP, ThreadFailure::Invalid { why });
        let given = self.named();
        if given.iter().all(|(_, v)| v.is_none()) {
            return Err(invalid("no limit of size is given"));
        }
        if given
            .iter()
            .any(|(_, v)| v.is_some_and(|x| !(x.is_finite() && x > 0.0)))
        {
            return Err(invalid("a limit would not be a finite number above zero"));
        }
        let zones = [
            (self.minor_min, self.minor_max),
            (self.pitch_min, self.pitch_max),
            (self.major_min, self.major_max),
        ];
        if zones
            .iter()
            .any(|&(min, max)| matches!((min, max), (Some(a), Some(b)) if b < a))
        {
            return Err(invalid(
                "the largest limit of a diameter would be below its smallest",
            ));
        }
        // The largest limit given of a diameter and the smallest given (after rule 2, its largest and smallest
        // limits where both are given); `None` where the family gives neither.
        let top = |(min, max): (Option<f64>, Option<f64>)| max.or(min);
        let bottom = |(min, max): (Option<f64>, Option<f64>)| min.or(max);
        for (smaller, larger) in [(0, 1), (1, 2), (0, 2)] {
            // The largest given of the smaller diameter and the smallest given of the larger, where both are given.
            let pair = zones
                .get(smaller)
                .zip(zones.get(larger))
                .and_then(|(&lo, &hi)| top(lo).zip(bottom(hi)));
            if pair.is_some_and(|(a, b)| a >= b) {
                return Err(invalid(
                    "the diameters would not be in order, minor below pitch below major",
                ));
            }
        }
        Ok(self)
    }

    /// Inch limits in millimetres, each as the limits files write it: `round(v * 25.4, 4)`.
    pub fn to_mm_as_written(&self) -> crate::Result<Limits> {
        let mm = |v: Option<f64>| -> crate::Result<Option<f64>> {
            match v {
                None => Ok(None),
                Some(x) => mm_as_written(x).map(Some).ok_or_else(|| {
                    SolidError::new(
                        OP,
                        ThreadFailure::Arithmetic {
                            what: "a limit in millimetres",
                        },
                    )
                }),
            }
        };
        Ok(Limits {
            major_max: mm(self.major_max)?,
            major_min: mm(self.major_min)?,
            pitch_max: mm(self.pitch_max)?,
            pitch_min: mm(self.pitch_min)?,
            minor_max: mm(self.minor_max)?,
            minor_min: mm(self.minor_min)?,
        })
    }
}

/// `x` when it is a finite number above zero, as a tolerance or a thread height must be;
/// [`ThreadFailure::Invalid`] with `why` otherwise. The families that give tolerances beside their limits check
/// each with it.
pub fn checked_positive(why: &'static str, x: f64) -> crate::Result<f64> {
    if x.is_finite() && x > 0.0 {
        Ok(x)
    } else {
        Err(SolidError::new(OP, ThreadFailure::Invalid { why }))
    }
}

/// Whether basic dimensions make a thread: `Ok` when both minor diameters are finite and above zero, each strictly
/// below the pitch diameter, the pitch diameter strictly below the major and, where a family gives one, the major
/// strictly below the internal thread's major; [`ThreadFailure::Invalid`] otherwise. `metric::basic`,
/// `buttress::metric_basic` and `buttress::inch_basic` check their result with it: their pitch has no lower bound
/// beside the diameter, and a pitch so fine (a ratio below about 1e-16) that subtracting it leaves the diameter
/// unchanged would otherwise give a thread with no depth.
pub fn checked_basic_in_order(
    minors: [f64; 2],
    pitch_diameter: f64,
    major: f64,
    major_internal: Option<f64>,
) -> crate::Result<()> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    let in_order = minors.iter().all(|&m| positive(m) && m < pitch_diameter)
        && pitch_diameter < major
        && positive(major)
        && major_internal.is_none_or(|e| positive(e) && major < e);
    if in_order {
        Ok(())
    } else {
        Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the pitch is too fine for the diameter: the basic diameters would not be in order",
            },
        ))
    }
}

/// `x` when it is finite and `above < x <= up_to`; the failure that says which otherwise
/// ([`ThreadFailure::NotFinite`] or [`ThreadFailure::OutOfRange`]).
pub fn checked_in_range(what: &'static str, x: f64, above: f64, up_to: f64) -> crate::Result<f64> {
    if !x.is_finite() {
        return Err(SolidError::new(OP, ThreadFailure::NotFinite { what }));
    }
    if x > above && x <= up_to {
        Ok(x)
    } else {
        Err(SolidError::new(
            OP,
            ThreadFailure::OutOfRange {
                what,
                value: x,
                above,
                up_to,
            },
        ))
    }
}

/// What a tolerance of a limits row stands on, for the provenance values that name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestsOn {
    /// The pitch diameter tolerance.
    PitchDiameterTolerance,
}

impl RestsOn {
    const fn words(self) -> &'static str {
        match self {
            RestsOn::PitchDiameterTolerance => "pitch diameter tolerance",
        }
    }

    fn from_words(text: &str) -> Option<RestsOn> {
        match text {
            "pitch diameter tolerance" => Some(RestsOn::PitchDiameterTolerance),
            _ => None,
        }
    }
}

/// Where the limits of a row come from: the values of the limits files' columns `limits_from` and
/// `tolerances_from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// `the handbook's table`: the thread and class stand in the handbook's printed tables (unified).
    HandbookTable,
    /// `the handbook's construction`: worked out by the construction the handbook's tables follow (unified).
    HandbookConstruction,
    /// `the specification's table`: printed in the specification's tables (UNJ).
    SpecificationTable,
    /// `the specification's construction`: worked out by the specification's construction (UNJ).
    SpecificationConstruction,
    /// `table`: the tolerance is printed in the handbook's table (inch buttress).
    Table,
    /// `formula`: the tolerance is worked out by the handbook's formula (inch buttress).
    Formula,
    /// `standard`: the deviation and both tolerances stand on the standard's own pages (metric, trapezoidal).
    Standard,
    /// `two publishers: ...`: the named tolerance is printed alike by two publishers (metric).
    TwoPublishers(RestsOn),
    /// `reference page: ...`: the named tolerance stands on one reference page only (metric, trapezoidal).
    ReferencePage(RestsOn),
}

impl Provenance {
    /// The text the limits files write.
    pub fn as_csv(self) -> String {
        match self {
            Provenance::HandbookTable => "the handbook's table".to_string(),
            Provenance::HandbookConstruction => "the handbook's construction".to_string(),
            Provenance::SpecificationTable => "the specification's table".to_string(),
            Provenance::SpecificationConstruction => "the specification's construction".to_string(),
            Provenance::Table => "table".to_string(),
            Provenance::Formula => "formula".to_string(),
            Provenance::Standard => "standard".to_string(),
            Provenance::TwoPublishers(r) => format!("two publishers: {}", r.words()),
            Provenance::ReferencePage(r) => format!("reference page: {}", r.words()),
        }
    }

    /// The provenance a limits file's cell names; `None` for any other text.
    pub fn from_csv(text: &str) -> Option<Provenance> {
        match text {
            "the handbook's table" => return Some(Provenance::HandbookTable),
            "the handbook's construction" => return Some(Provenance::HandbookConstruction),
            "the specification's table" => return Some(Provenance::SpecificationTable),
            "the specification's construction" => {
                return Some(Provenance::SpecificationConstruction)
            }
            "table" => return Some(Provenance::Table),
            "formula" => return Some(Provenance::Formula),
            "standard" => return Some(Provenance::Standard),
            _ => {}
        }
        if let Some(rest) = text.strip_prefix("two publishers: ") {
            return RestsOn::from_words(rest).map(Provenance::TwoPublishers);
        }
        if let Some(rest) = text.strip_prefix("reference page: ") {
            return RestsOn::from_words(rest).map(Provenance::ReferencePage);
        }
        None
    }
}

/// A value a standard prints differently from its rule, kept as printed (the rule modules' stored exceptions): what
/// it is, the printed text, the value used and the rule's value beside it. The pipe and hose families give it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeptAsPrinted {
    /// What the value is.
    pub what: &'static str,
    /// The value as printed.
    pub printed: &'static str,
    /// The value used, the printed one.
    pub value: f64,
    /// What the rule gives instead.
    pub construction: f64,
    /// Where it stands and why it is kept.
    pub why: &'static str,
}

/// A limit of a result given as the source prints it where the construction gives another: which limit (a
/// family's own `Quantity`), the value given and the construction's value. The Acme, STI and UNJ families give it
/// as their `KeptLimit`; the unified family's `KeptLimit` also says whether the cell itself is printed so, and stays
/// its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeptLimit<Q> {
    /// The limit.
    pub quantity: Q,
    /// The value given (the printed one), in the unit of the standard.
    pub value: f64,
    /// The construction's value.
    pub construction: f64,
}

// ---------------------------------------------------------------------------------------------------------------
// How a rule stands: for the families that rest on publishers' values
// ---------------------------------------------------------------------------------------------------------------

/// How a rule of the database stands: the four bases of RULES.md ("Basis", in its introduction).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Basis {
    /// *stated in a free source*: the words are in a local file.
    StatedInAFreeSource,
    /// *stated in a free source, details inferred*: the formula is stated, its rounding or constants were found
    /// from the numbers.
    StatedDetailsInferred,
    /// *inferred from the numbers*: a rule that reproduces the table but is written in no free page.
    InferredFromTheNumbers,
    /// *no rule: a true input*: a committee's choice or a measured value, held as a list.
    NoRuleATrueInput,
}

impl Basis {
    /// The words RULES.md writes for the basis.
    pub const fn words(self) -> &'static str {
        match self {
            Basis::StatedInAFreeSource => "stated in a free source",
            Basis::StatedDetailsInferred => "stated in a free source, details inferred",
            Basis::InferredFromTheNumbers => "inferred from the numbers",
            Basis::NoRuleATrueInput => "no rule: a true input",
        }
    }
}

impl fmt::Display for Basis {
    /// The words RULES.md writes ([`Basis::words`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.words())
    }
}

/// Where the sizes and the dimensions of a family stand, for a family that rests on publishers' values (the
/// knuckle, Pg and square families).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Standing {
    /// How the list of sizes stands.
    pub sizes: Basis,
    /// How the dimensions stand; `None` where the family gives no dimensions beyond the diameter and the pitch.
    pub dimensions: Option<Basis>,
    /// The sources the values rest on, in a few words.
    pub sources: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: [Option<f64>; 6]) -> Limits {
        let [major_max, major_min, pitch_max, pitch_min, minor_max, minor_min] = v;
        Limits {
            major_max,
            major_min,
            pitch_max,
            pitch_min,
            minor_max,
            minor_min,
        }
    }

    /// The thread failure a result fails with; `None` for a result that is `Ok`.
    fn failure<T>(r: crate::Result<T>) -> Option<ThreadFailure> {
        r.err().and_then(|e| e.thread_failure().copied())
    }

    /// Each clause of the rule refuses on its own, and the limits the families leave out take no part.
    #[test]
    fn the_rule_of_a_thread() {
        let thread = l([
            Some(0.25),
            Some(0.2408),
            Some(0.2164),
            Some(0.2127),
            Some(0.1876),
            None,
        ]);
        assert_eq!(thread.checked_as_thread(), Ok(thread));
        let nut = l([
            None,
            Some(0.25),
            Some(0.2224),
            Some(0.2175),
            Some(0.207),
            Some(0.196),
        ]);
        assert_eq!(nut.checked_as_thread(), Ok(nut));
        let pitch_only = l([None, None, Some(0.2803), Some(0.2768), None, None]);
        assert_eq!(pitch_only.checked_as_thread(), Ok(pitch_only));
        let no_pitch = l([Some(0.5), None, None, None, Some(0.4), None]);
        assert_eq!(no_pitch.checked_as_thread(), Ok(no_pitch));
        let invalid = |x: Limits| {
            matches!(
                failure(x.checked_as_thread()),
                Some(ThreadFailure::Invalid { .. })
            )
        };
        assert!(invalid(Limits::default()));
        for bad in [0.0, -0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                invalid(Limits {
                    minor_max: Some(bad),
                    ..thread
                }),
                "{bad}"
            );
        }
        assert!(invalid(Limits {
            pitch_min: Some(0.2165),
            ..thread
        })); // a pitch zone below zero width
        assert!(invalid(Limits {
            minor_max: Some(0.2127),
            ..thread
        })); // the minor reaches the pitch diameter
        assert!(invalid(Limits {
            pitch_max: Some(0.2408),
            ..thread
        })); // the pitch reaches the major diameter
        assert!(invalid(Limits {
            minor_max: Some(0.5),
            ..no_pitch
        })); // with no pitch limit, minor against major
             // A zone of zero width is a thread (no largest limit below its smallest).
        let zero = Limits {
            pitch_min: Some(0.2164),
            ..thread
        };
        assert_eq!(zero.checked_as_thread(), Ok(zero));
    }

    #[test]
    fn positive() {
        assert_eq!(checked_positive("t", 0.1), Ok(0.1));
        for bad in [0.0, -0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                failure(checked_positive("t", bad)),
                Some(ThreadFailure::Invalid { why: "t" })
            );
        }
    }

    #[test]
    fn basic_diameters_must_be_strictly_in_order_and_above_zero() {
        assert_eq!(
            checked_basic_in_order([0.8, 0.9], 0.95, 1.0, Some(1.01)),
            Ok(())
        );
        assert_eq!(checked_basic_in_order([0.8, 0.9], 0.95, 1.0, None), Ok(()));
        for (minors, pd, major, internal) in [
            ([1.0, 1.0], 1.0, 1.0, None),
            ([0.8, 0.95], 0.95, 1.0, None),
            ([0.8, 0.9], 1.0, 1.0, None),
            ([0.8, 0.9], 0.95, 1.0, Some(1.0)),
            ([0.0, 0.9], 0.95, 1.0, None),
            ([-0.1, 0.9], 0.95, 1.0, None),
            ([f64::NAN, 0.9], 0.95, 1.0, None),
            ([0.8, 0.9], 0.95, f64::INFINITY, None),
            ([0.8, 0.9], 0.95, 1.0, Some(f64::NAN)),
        ] {
            assert!(
                matches!(
                    failure(checked_basic_in_order(minors, pd, major, internal)),
                    Some(ThreadFailure::Invalid { .. })
                ),
                "{minors:?} {pd} {major} {internal:?}"
            );
        }
    }
}
