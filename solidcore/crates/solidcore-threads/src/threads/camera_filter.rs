//! Photographic lens filter screw threads (ISO 1948:1987 and JIS B 7111:2019 Annex JA): the 28 nominal sizes
//! with their pitches (0.5 mm, 0.75 mm, 1.0 mm), ISO 724 basic dimensions on the ISO 68-1 M profile, and ISO 965-1
//! limits of size.
//!
//! ISO 1948:1987 Table 1 defines 25 screw-thread sizes (8 at pitch 0.5 mm, 12 at pitch 0.75 mm, 5 at pitch 1.0 mm);
//! JIS B 7111:2019 (MOD of ISO 1948:1987) adds M27x0.5, M34x0.5 and M37.5x0.5 in Annex JA, giving 28 sizes in all.
//! None of these diameter-and-pitch pairs appear in ISO 261 coarse or fine series, so filter designations stay
//! distinct from general-purpose metric designations.
//!
//! Both standards specify the ISO 68-1 basic profile, ISO 724 basic dimensions ([`metric::basic`]), and ISO 965-1
//! tolerance classes ([`metric::limits`]). Millimetres throughout.

use core::fmt;

use crate::error::threads::ThreadFailure;
use crate::threads::metric::{self, Basic, Class, ClassLimits, Profile};
use crate::threads::num::hundredths;
use crate::threads::types::checked_in_range;
use crate::SolidError;

/// The operation a failure of this module names.
const OP: &str = "threads::camera_filter";

/// Byte limit on designation inputs so hostile oversized text is rejected without allocating.
const MAX_DESIGNATION_INPUT_BYTES: usize = 256;

/// All 28 camera filter thread sizes as `(diameter_hundredths, pitch_hundredths)` in millimetres:
///
/// - pitch 0.5 mm (11 sizes): 13.5, 16.5, 19.5, 22.5, 25.5, 27, 30.5, 34, 35.5, 37.5, 40.5
/// - pitch 0.75 mm (12 sizes): 43, 46, 49, 52, 55, 58, 60, 62, 67, 72, 77, 82
/// - pitch 1.0 mm (5 sizes): 86, 95, 100, 112, 122
pub const SIZES: [(u32, u32); 28] = [
    (1350, 50),
    (1650, 50),
    (1950, 50),
    (2250, 50),
    (2550, 50),
    (2700, 50),
    (3050, 50),
    (3400, 50),
    (3550, 50),
    (3750, 50),
    (4050, 50),
    (4300, 75),
    (4600, 75),
    (4900, 75),
    (5200, 75),
    (5500, 75),
    (5800, 75),
    (6000, 75),
    (6200, 75),
    (6700, 75),
    (7200, 75),
    (7700, 75),
    (8200, 75),
    (8600, 100),
    (9500, 100),
    (10000, 100),
    (11200, 100),
    (12200, 100),
];

/// Series of the camera filter family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Series {
    /// Screw-in photographic lens filter threads (ISO 1948:1987 / JIS B 7111:2019).
    CameraFilter,
}

impl Series {
    /// Every series of this family.
    pub const ALL: [Series; 1] = [Series::CameraFilter];

    /// The catalogue's name for this series.
    pub const fn name(self) -> &'static str {
        match self {
            Series::CameraFilter => "Camera filter (ISO 1948)",
        }
    }

    /// Reads the catalogue's name for a series, ignoring case and surrounding spaces.
    pub fn from_name(name: &str) -> Option<Series> {
        let trimmed = name.trim();
        Self::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(trimmed))
    }

    /// Every thread of this series, sorted by major diameter.
    pub fn threads(self) -> Vec<Thread> {
        match self {
            Series::CameraFilter => all_threads(),
        }
    }
}

impl fmt::Display for Series {
    /// The series name ([`Series::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A screw-in photographic lens filter thread of ISO 1948 / JIS B 7111.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Thread {
    diameter: u32,
    pitch: u32,
}

impl Thread {
    /// Constructs a camera filter thread if `(diameter_hundredths, pitch_hundredths)` is one of [`SIZES`].
    pub fn new(diameter_hundredths: u32, pitch_hundredths: u32) -> Option<Thread> {
        SIZES
            .binary_search(&(diameter_hundredths, pitch_hundredths))
            .ok()
            .map(|_| Thread {
                diameter: diameter_hundredths,
                pitch: pitch_hundredths,
            })
    }

    /// Parses a camera filter designation (`M52x0.75`, `M40.5 x 0.5`, `M40,5 × 0,5`, case- and space-insensitive).
    /// Requires the `M` prefix, an `x` or `×` pitch separator, and an explicit pitch so coarse designations such as
    /// `M27` never collide with ISO 261 coarse threads.
    pub fn from_designation(text: &str) -> crate::Result<Thread> {
        let missing = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "camera filter thread of that designation",
                },
            )
        };
        let trimmed = text.trim();
        if trimmed.len() > MAX_DESIGNATION_INPUT_BYTES {
            return Err(missing());
        }
        let squeezed: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let rest = squeezed.strip_prefix('M').ok_or_else(missing)?;
        let (d_str, p_str) = rest.split_once(['X', '×']).ok_or_else(missing)?;
        let d = metric::parse_hundredths(d_str).ok_or_else(missing)?;
        let p = metric::parse_hundredths(p_str).ok_or_else(missing)?;
        Thread::new(d, p).ok_or_else(missing)
    }

    /// The series ([`Series::CameraFilter`]).
    pub const fn series(self) -> Series {
        Series::CameraFilter
    }

    /// Nominal major diameter in hundredths of a millimetre.
    pub const fn diameter_hundredths(self) -> u32 {
        self.diameter
    }

    /// Thread pitch in hundredths of a millimetre.
    pub const fn pitch_hundredths(self) -> u32 {
        self.pitch
    }

    /// Nominal major diameter in millimetres.
    pub fn diameter(self) -> f64 {
        f64::from(self.diameter) / 100.0
    }

    /// Thread pitch in millimetres.
    pub fn pitch(self) -> f64 {
        f64::from(self.pitch) / 100.0
    }

    /// The standard designation (`M40.5x0.5`, `M52x0.75`, `M86x1`).
    pub fn designation(self) -> String {
        format!(
            "M{}x{}",
            metric::mm_text(self.diameter),
            metric::mm_text(self.pitch)
        )
    }

    /// ISO 724 basic dimensions in millimetres on the ISO 68-1 M profile.
    pub fn basic(self) -> crate::Result<Basic> {
        metric::basic(Profile::M, self.diameter(), self.pitch())
    }

    /// The recommended ISO 965-1 tolerance classes whose limits exist at this diameter and pitch.
    pub fn classes(self) -> Vec<Class> {
        Class::RECOMMENDED
            .into_iter()
            .filter(|&c| self.limits(c).is_ok())
            .collect()
    }

    /// Limits of size in an ISO 965-1 tolerance class ([`metric::limits`]).
    pub fn limits(self, class: Class) -> crate::Result<ClassLimits> {
        metric::limits(Profile::M, self.diameter(), self.pitch(), class)
    }
}

impl fmt::Display for Thread {
    /// The designation ([`Thread::designation`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.designation())
    }
}

/// Every camera filter thread in [`SIZES`], sorted by major diameter.
pub fn all_threads() -> Vec<Thread> {
    SIZES
        .into_iter()
        .map(|(diameter, pitch)| Thread { diameter, pitch })
        .collect()
}

/// Finds the camera filter thread with this diameter and pitch in millimetres, matching within `1e-9` mm of whole
/// hundredths of a millimetre (same matching tolerance as [`metric::find_in`]).
pub fn find(diameter: f64, pitch: f64) -> crate::Result<Thread> {
    checked_in_range("diameter", diameter, 0.0, metric::MAX_DIAMETER)?;
    checked_in_range("pitch", pitch, 0.0, metric::MAX_DIAMETER)?;
    let missing = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "camera filter thread of that size",
            },
        )
    };
    let d = hundredths(diameter).ok_or_else(missing)?;
    let p = hundredths(pitch).ok_or_else(missing)?;
    Thread::new(d, p).ok_or_else(missing)
}
