//! Custom threads: the profile of a standard's construction at a diameter and pitch no standard lists.
//!
//! A custom thread is written after the word `Custom` with its major diameter d and pitch P in millimetres, the
//! way the standards write theirs: a V as `Custom <d>x<P>x<angle>`, its included angle in degrees last
//! (`Custom 10x1.5x60`, `Custom 10x1.5x90`); every other profile as `Custom <symbol><d>x<P>`, its symbol
//! ([`Profile::token`]) run into its size (`Custom Tr20x2.5`, `Custom Acme25.4x5.08`, `Custom S20x4`, `Custom
//! Butt38.1x3.175`, `Custom Square20x4`). [`Thread::from_designation`] reads it in any case, with any spaces
//! between the word, a symbol and the size and around each `x` (never inside a number), `x`, `X` or `×` between
//! the numbers and a decimal point or comma. [`Thread::designation`] writes it back as above, each number without
//! trailing zeros. A designation names the thread's size and profile alone: its hand and its number of starts are
//! the thread feature's. [`Thread::of_mm`] makes the thread of a profile, a diameter and a pitch in millimetres
//! ([`Profile::v`] a V of an angle in degrees), each held to six decimals as its designation writes it.
//!
//! # The profiles
//!
//! Each is its standard's basic construction ([`basic`]) at any diameter and pitch, with the families' own
//! constants and rules:
//!
//! - `V<angle>`, [`Profile::V`]: the basic profile of ISO 68-1 with its fundamental triangle at the included angle
//!   a, from 20 to 90 degrees ([`V_ANGLE_DEGREES`]): H = P / (2 tan(a/2)), the pitch diameter d - 3H/4 and the
//!   internal thread's minor diameter D1 = d - 5H/4, to which both sides are 5H/8 deep; the external thread's
//!   crest flat P/8 at d and its root flat P/4 at D1, the internal thread's crest flat P/4 at D1 and its root flat
//!   P/8 at d. At 60 degrees it is the ISO metric basic profile (ISO 724's 0.649519 P and 1.082532 P are 3H/4 and
//!   5H/4 to six places).
//! - `Tr`, [`Profile::Trapezoidal`]: the design profile of ISO 2904, 30 degrees: d2 = d - P/2, D1 = d - P, the
//!   external root d3 = d - P - 2 ac and the internal root D4 = d + 2 ac, with the crest clearance ac of the
//!   trapezoidal family's rule at any pitch ([`trapezoidal::crest_clearance_mm`]: 0.15 mm up to a pitch of
//!   1.5 mm, 0.25 mm up to 5, 0.5 mm up to 12, 1 mm above).
//! - `Acme`, [`Profile::Acme`]: the general purpose Acme form of handbook H28 (1957) part III section XII, 29
//!   degrees: h = P/2, d2 = d - P/2, D1 = d - P, the external root the clearance c below D1 and the internal root
//!   c above d, where c is 0.020 in for 10 threads per inch and coarser (a pitch of 2.54 mm and over) and 0.010 in
//!   for finer ([`acme::crest_clearance`]).
//! - `S`, [`Profile::MetricButtress`]: the metric buttress thread of DIN 513 as the buttress family builds it
//!   ([`buttress::metric_basic`]), flanks of 3 and 30 degrees: d2 = d - 0.75 P, D1 = d - 1.5 P, the external root
//!   d3 = d - 2 x 0.86777 P and the internal root at d.
//! - `Butt`, [`Profile::InchButtress`]: the inch buttress form of handbook H28 (1957) part III section XIV, as the
//!   buttress family builds it ([`buttress::inch_basic`]), flanks of 7 and 45 degrees: h = 0.6 P, d2 = d - 0.6 P,
//!   D1 = d - 1.2 P, the external root Ks = d - 1.32542 P (hs = 0.66271 P deep) and the internal root Dn = d +
//!   0.12542 P, the crest flat F = 0.16316 P. The handbook's factors are fractions of the pitch, so they hold in
//!   millimetres as they do in inches.
//! - `Square`, [`Profile::Square`]: square flanks, each side half a pitch deep ([`square::USUAL_DEPTH_FACTOR`]),
//!   tooth and groove each half a pitch wide.
//!
//! # What a custom thread has
//!
//! Its basic dimensions and, through the catalogue's item `Custom`
//! ([`crate::threads::catalogue::Item::Custom`]), its basic groove of each side and one tap drill, the internal
//! thread's basic minor diameter. It has no tolerance class (no standard gives one at a size no standard lists)
//! and no taper.
//!
//! Millimetres throughout. Every number is held exactly, to six decimals: the diameter and the pitch in
//! nanometres, a V's angle in millionths of a degree. A designation that names no thread is refused with a
//! [`ThreadFailure`] that says why: [`ThreadFailure::NotFound`] for a text that does not start with the word
//! `Custom` or names no profile of the list; [`ThreadFailure::Invalid`] for a number that is none or has more than
//! six decimals, a V's angle outside 20 to 90 degrees, a size not written `<d>x<P>` and a pitch too coarse for the
//! diameter; [`ThreadFailure::OutOfRange`] for a diameter not above zero or above [`MAX_DIAMETER_MM`] and a pitch
//! not above zero or above the diameter.

use core::fmt;

use crate::math::det;
use crate::threads::catalogue::{ACME_INCLUDED_ANGLE, MAX_DESIGNATION_BYTES};
use crate::threads::types::{checked_basic_in_order, checked_in_range};
use crate::threads::ThreadFailure;
use crate::threads::{acme, buttress, square, trapezoidal};
use crate::SolidError;

/// The operation the failures of this module name.
const OP: &str = "threads::custom";

/// The word a custom thread's designation starts with.
pub const WORD: &str = "Custom";

/// The decimals of every number of a custom designation: six, so that the diameter and the pitch are whole
/// nanometres and a V's angle whole millionths of a degree.
pub const PLACES: usize = 6;

/// The smallest and the largest included angle of a custom V, degrees; both are taken.
pub const V_ANGLE_DEGREES: (u32, u32) = (20, 90);

/// The largest major diameter of a custom thread, millimetres: the metric family's
/// ([`crate::threads::metric::MAX_DIAMETER`]).
pub const MAX_DIAMETER_MM: f64 = 10_000.0;

/// Millimetres in an inch.
const MM_PER_INCH: f64 = 25.4;

/// What the refusal of a symbol that names no profile of the list says was looked for.
const NO_PROFILE: &str =
    "custom thread profile symbol (Tr, Acme, S, Butt or Square; a V is written by its angle)";

/// Why a custom designation of neither form is refused.
const FORMS: &str = "a custom thread is written Custom <d>x<P>x<angle> for a V (Custom 10x1.5x60) or Custom \
                     <symbol><d>x<P> for another profile, its symbol Tr, Acme, S, Butt or Square (Custom Tr20x2.5)";

/// Why a number with more decimals than [`PLACES`] is refused.
const SIX_DECIMALS: &str = "a custom thread's numbers have at most six decimals";

/// Why a V's angle outside [`V_ANGLE_DEGREES`] is refused.
const ANGLE_RANGE: &str = "a custom V thread's included angle is from 20 to 90 degrees";

/// The profile of a custom thread, by the token its designation writes; the module doc gives each one's
/// construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profile {
    /// `V<angle>`: a symmetric V of ISO 68-1's basic construction at this included angle, in millionths of a
    /// degree (`V60` is `V(60_000_000)`), from 20 to 90 degrees ([`V_ANGLE_DEGREES`]).
    V(u32),
    /// `Tr`: the trapezoidal design profile of ISO 2904, 30 degrees.
    Trapezoidal,
    /// `Acme`: the general purpose Acme form, 29 degrees.
    Acme,
    /// `S`: the metric buttress form of DIN 513, flanks of 3 and 30 degrees.
    MetricButtress,
    /// `Butt`: the inch buttress form, flanks of 7 and 45 degrees.
    InchButtress,
    /// `Square`: square flanks, half a pitch deep.
    Square,
}

impl Profile {
    /// The profile a token names, in any case, with spaces around it and between a V and its angle: `V60`,
    /// `v 47.5`, `Tr`, `ACME`, `S`, `butt`, `Square`. [`ThreadFailure::NotFound`] for a token of no profile of the
    /// list (and for one longer than [`MAX_DESIGNATION_BYTES`]); [`ThreadFailure::Invalid`] for a V whose angle is
    /// no number, has more than six decimals or lies outside 20 to 90 degrees.
    pub fn from_token(token: &str) -> crate::Result<Profile> {
        if token.len() > MAX_DESIGNATION_BYTES {
            return Err(not_a_profile());
        }
        let t = token.trim();
        let letters = t
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(t.len());
        let (word, rest) = t.split_at_checked(letters).unwrap_or((t, ""));
        let rest = rest.trim();
        let alone = |p: Profile| {
            if rest.is_empty() {
                Ok(p)
            } else {
                Err(not_a_profile())
            }
        };
        match word.to_ascii_lowercase().as_str() {
            "v" => angle(rest).map(Profile::V),
            "tr" => alone(Profile::Trapezoidal),
            "acme" => alone(Profile::Acme),
            "s" => alone(Profile::MetricButtress),
            "butt" => alone(Profile::InchButtress),
            "square" => alone(Profile::Square),
            _ => Err(not_a_profile()),
        }
    }

    /// The V of an included angle in degrees, held to six decimals as its designation writes it (`V60` for 60, the
    /// nearest whole millionth of a degree): [`ThreadFailure::NotFinite`] for an angle that is no number,
    /// [`ThreadFailure::Invalid`] for one outside 20 to 90 degrees ([`V_ANGLE_DEGREES`]).
    pub fn v(included: f64) -> crate::Result<Profile> {
        if !included.is_finite() {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFinite {
                    what: "included angle",
                },
            ));
        }
        let millionths = (included * 1e6).round();
        if !(0.0..=f64::from(u32::MAX)).contains(&millionths) {
            return Err(invalid(ANGLE_RANGE));
        }
        checked_angle(millionths as u64).map(Profile::V)
    }

    /// The profile's symbol: `Tr`, `Acme`, `S`, `Butt` or `Square`, which a designation runs into the size; a V's
    /// is `V` and its angle (`V60`, `V47.5`, the angle without trailing zeros), which a designation writes by the
    /// angle alone, after the size ([`Thread::designation`]).
    pub fn token(self) -> String {
        match self {
            Profile::V(angle) => format!("V{}", millionths_text(u64::from(angle))),
            Profile::Trapezoidal => "Tr".to_string(),
            Profile::Acme => "Acme".to_string(),
            Profile::MetricButtress => "S".to_string(),
            Profile::InchButtress => "Butt".to_string(),
            Profile::Square => "Square".to_string(),
        }
    }

    /// The angles of the two flanks, degrees, each from the normal to the axis, a buttress profile's pressure flank
    /// first: half the included angle each for a V (30 and 30 for `V60`), 15 and 15 for `Tr`
    /// ([`trapezoidal::FLANK_ANGLE_DEGREES`]), 14.5 and 14.5 for `Acme` ([`ACME_INCLUDED_ANGLE`]), 3 and 30 for `S`
    /// ([`buttress::METRIC_FLANK_DEGREES`]), 7 and 45 for `Butt`; `None` for the square profile, as for the
    /// catalogue's square thread.
    pub fn flanks(self) -> Option<(f64, f64)> {
        let symmetric = |included: f64| Some((included / 2.0, included / 2.0));
        match self {
            Profile::V(angle) => symmetric(degrees(angle)),
            Profile::Trapezoidal => symmetric(trapezoidal::FLANK_ANGLE_DEGREES),
            Profile::Acme => symmetric(ACME_INCLUDED_ANGLE),
            Profile::MetricButtress => Some(buttress::METRIC_FLANK_DEGREES),
            Profile::InchButtress => Some((
                buttress::PRESSURE_FLANK_DEGREES,
                buttress::CLEARANCE_FLANK_DEGREES,
            )),
            Profile::Square => None,
        }
    }
}

impl fmt::Display for Profile {
    /// The token ([`Profile::token`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.token())
    }
}

/// A custom thread: a profile ([`Profile`]) at a major diameter and a pitch, each held exactly in nanometres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Thread {
    profile: Profile,
    /// The major diameter, nanometres.
    major: u64,
    /// The pitch, nanometres.
    pitch: u64,
}

/// The basic dimensions of a custom thread, millimetres, unrounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basic {
    /// The major diameter d of the external thread.
    pub major: f64,
    /// The pitch P.
    pub pitch: f64,
    /// The basic pitch diameter d2 = D2, where tooth and groove are each half a pitch wide.
    pub pitch_diameter: f64,
    /// The external thread's root (minor) diameter d3: D1 for a V and the square profile, below it by the
    /// profile's clearance or form for the others.
    pub minor_external: f64,
    /// The internal thread's minor diameter D1, its crest.
    pub minor_internal: f64,
    /// The internal thread's major diameter D4, its root: d for a V, the metric buttress and the square profile,
    /// above it by the profile's clearance or form for the others.
    pub major_internal: f64,
    /// The height of the external thread from its crest to its root, (d - d3) / 2: 5H/8 for a V, ISO 2904's h3
    /// for `Tr`, DIN 513's h3 for `S`, the handbook's hs for `Butt`, h and half the clearance for `Acme`, half a
    /// pitch for the square profile.
    pub thread_height: f64,
    /// The crest clearance ac of the trapezoidal profile (ISO 2904); `None` for the others.
    pub crest_clearance: Option<f64>,
}

impl Thread {
    /// The custom thread of this profile, major diameter and pitch (nanometres: `10_000_000` is 10 mm) when the
    /// profile's construction makes a thread of them ([`basic`]); the construction's refusal otherwise.
    pub fn new(profile: Profile, major_nm: u64, pitch_nm: u64) -> crate::Result<Thread> {
        let thread = Thread {
            profile,
            major: major_nm,
            pitch: pitch_nm,
        };
        thread.basic()?;
        Ok(thread)
    }

    /// The thread a designation names, `Custom <d>x<P>x<angle>` (a V) or `Custom <symbol><d>x<P>` read as the module
    /// doc says, or the failure that says why it names none: [`ThreadFailure::NotFound`] for a text that does not
    /// start with the word `Custom`, is longer than [`MAX_DESIGNATION_BYTES`] or has a symbol of no profile of the
    /// list; [`ThreadFailure::Invalid`] for a text of neither form (the old `V<angle>` symbol among them), a number
    /// that is no decimal number or has more than six decimals, and a V's angle outside 20 to 90 degrees;
    /// [`ThreadFailure::OutOfRange`] for a diameter or pitch not above zero; and the refusals of [`basic`] for the
    /// numbers (a diameter above [`MAX_DIAMETER_MM`], a pitch above the diameter or too coarse for it).
    pub fn from_designation(text: &str) -> crate::Result<Thread> {
        let missing = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "custom thread of that designation (Custom <d>x<P>x<angle> or Custom <symbol><d>x<P>)",
                },
            )
        };
        if text.len() > MAX_DESIGNATION_BYTES {
            return Err(missing());
        }
        let rest = after_word(text).ok_or_else(missing)?.trim_start();
        // A letter starts a profile's symbol, run into its size or spaced from it; a digit or a point starts a
        // V's size and angle.
        let letters = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (symbol, size) = rest.split_at_checked(letters).unwrap_or((rest, ""));
        let numbers: Vec<&str> = size.split(['x', 'X', '×']).map(str::trim).collect();
        let (profile, d, p) = match (symbol, numbers.as_slice()) {
            ("", [d, p, a]) => (Profile::V(angle(a)?), *d, *p),
            (s, [d, p]) if !s.is_empty() && !s.eq_ignore_ascii_case("v") => {
                (Profile::from_token(s)?, *d, *p)
            }
            _ => return Err(invalid(FORMS)),
        };
        let major = length(
            "diameter",
            d,
            "the diameter of a custom thread is not a decimal number",
            MAX_DIAMETER_MM,
        )?;
        let pitch = length(
            "pitch",
            p,
            "the pitch of a custom thread is not a decimal number",
            mm(major),
        )?;
        Thread::new(profile, major, pitch)
    }

    /// The custom thread of this profile at a major diameter and a pitch in millimetres, each held to six decimals
    /// as its designation writes it (the nearest whole nanometre): [`ThreadFailure::NotFinite`] or
    /// [`ThreadFailure::OutOfRange`] for a diameter not above zero or above [`MAX_DIAMETER_MM`] and a pitch not
    /// above zero or above the diameter, and the refusals of [`basic`] for the numbers held (a pitch too coarse for
    /// the diameter).
    pub fn of_mm(profile: Profile, major_mm: f64, pitch_mm: f64) -> crate::Result<Thread> {
        let d = checked_in_range("diameter", major_mm, 0.0, MAX_DIAMETER_MM)?;
        let p = checked_in_range("pitch", pitch_mm, 0.0, d)?;
        Thread::new(profile, nanometres(d), nanometres(p))
    }

    /// The profile.
    pub const fn profile(self) -> Profile {
        self.profile
    }

    /// The major diameter, millimetres (the float nearest its six-place decimal).
    pub fn major_mm(self) -> f64 {
        mm(self.major)
    }

    /// The pitch, millimetres (the float nearest its six-place decimal).
    pub fn pitch_mm(self) -> f64 {
        mm(self.pitch)
    }

    /// The designation with each number to as many decimals as it has: a V's `Custom <d>x<P>x<angle>` (`Custom
    /// 10x1.5x60`, `Custom 8x0.75x47.5`), another profile's `Custom <symbol><d>x<P>` (`Custom Tr20x2.5`, `Custom
    /// Acme25.4x5.08`). It reads back as this thread.
    pub fn designation(self) -> String {
        let (d, p) = (millionths_text(self.major), millionths_text(self.pitch));
        match self.profile {
            Profile::V(angle) => format!("{WORD} {d}x{p}x{}", millionths_text(u64::from(angle))),
            other => format!("{WORD} {}{d}x{p}", other.token()),
        }
    }

    /// The basic dimensions ([`basic`]).
    pub fn basic(self) -> crate::Result<Basic> {
        basic(self.profile, self.major_mm(), self.pitch_mm())
    }
}

impl fmt::Display for Thread {
    /// The designation ([`Thread::designation`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.designation())
    }
}

/// The basic dimensions of a custom thread of this profile, major diameter and pitch, millimetres, by the profile's
/// construction (the module doc). The diameter must lie above 0 and up to [`MAX_DIAMETER_MM`], the pitch above 0
/// and up to the diameter (else [`ThreadFailure::NotFinite`] or [`ThreadFailure::OutOfRange`]);
/// [`ThreadFailure::Invalid`] for a V's angle outside 20 to 90 degrees, for a pitch so coarse for the diameter that
/// a minor diameter would not be above zero, and for a pitch so fine beside the diameter (below about 1e-16 of it)
/// that the diameters would not be strictly in order ([`checked_basic_in_order`]).
pub fn basic(profile: Profile, major_mm: f64, pitch_mm: f64) -> crate::Result<Basic> {
    let d = checked_in_range("diameter", major_mm, 0.0, MAX_DIAMETER_MM)?;
    let p = checked_in_range("pitch", pitch_mm, 0.0, d)?;
    // The profile's pitch diameter, external root, internal minor (crest) and internal root, and its crest
    // clearance where it is a trapezoidal one.
    let (pitch_diameter, minor_external, minor_internal, major_internal, crest_clearance) =
        match profile {
            Profile::V(angle) => {
                let half = degrees(checked_angle(u64::from(angle))?).to_radians() / 2.0;
                let h = p / (2.0 * det::tan(half));
                let minor = d - 1.25 * h;
                (d - 0.75 * h, minor, minor, d, None)
            }
            Profile::Trapezoidal => {
                let ac = trapezoidal::crest_clearance_mm(p).ok_or_else(|| {
                    SolidError::new(
                        OP,
                        ThreadFailure::Arithmetic {
                            what: "crest clearance",
                        },
                    )
                })?;
                (
                    d - trapezoidal::K_PITCH * p,
                    d - p - 2.0 * ac,
                    d - p,
                    d + 2.0 * ac,
                    Some(ac),
                )
            }
            Profile::Acme => {
                let h = acme::ACME_HEIGHT * p;
                let c = acme::crest_clearance(MM_PER_INCH / p) * MM_PER_INCH;
                (d - h, d - 2.0 * h - c, d - 2.0 * h, d + c, None)
            }
            Profile::MetricButtress => {
                let b = buttress::metric_basic(d, p)?;
                (
                    b.pitch_diameter,
                    b.minor_external,
                    b.minor_internal,
                    b.major_internal.unwrap_or(d),
                    None,
                )
            }
            Profile::InchButtress => {
                let h = buttress::ENGAGEMENT_HEIGHT * p;
                let minor_external = d - buttress::EXTERNAL_MINOR_FACTOR * p;
                let major_internal = d + buttress::INTERNAL_MAJOR_FACTOR * p;
                (d - h, minor_external, d - 2.0 * h, major_internal, None)
            }
            Profile::Square => {
                let depth = square::USUAL_DEPTH_FACTOR * p;
                let minor = d - 2.0 * depth;
                (d - depth, minor, minor, d, None)
            }
        };
    if !(minor_external > 0.0 && minor_internal > 0.0) {
        return Err(invalid(
            "the pitch is too coarse for the diameter: the minor diameter would not be above zero",
        ));
    }
    checked_basic_in_order(
        [minor_external, minor_internal],
        pitch_diameter,
        d,
        (major_internal > d).then_some(major_internal),
    )?;
    Ok(Basic {
        major: d,
        pitch: p,
        pitch_diameter,
        minor_external,
        minor_internal,
        major_internal,
        thread_height: (d - minor_external) / 2.0,
        crest_clearance,
    })
}

/// Whether a text is written as a custom thread: it starts with the word `Custom`, in any case. The catalogue reads
/// such a text as a custom thread or refuses it with the reason ([`Thread::from_designation`]).
pub(crate) fn is_custom(text: &str) -> bool {
    after_word(text).is_some()
}

/// The text after the word `Custom` that a custom designation starts with (in any case, spaces before it ignored);
/// `None` for a text that does not start with it.
fn after_word(text: &str) -> Option<&str> {
    let t = text.trim_start();
    let head = t.get(..WORD.len())?;
    if head.eq_ignore_ascii_case(WORD) {
        t.get(WORD.len()..)
    } else {
        None
    }
}

/// A number as a custom designation writes it.
enum Number {
    /// Above zero, with at most six decimals: in millionths.
    Millionths(u64),
    /// Zero or negative, or too large for its millionths to be held: its value.
    Beyond(f64),
    /// Above zero, with more than six decimals.
    TooFine,
}

/// The number a text writes: an optional sign and digits with at most one decimal point or comma (`10`, `1.5`,
/// `0,75`, `.5`, `-1`). `None` for any other text.
fn number(text: &str) -> Option<Number> {
    let t = text.replace(',', ".");
    let unsigned = t.strip_prefix(['-', '+']).unwrap_or(&t);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(fraction) || (whole.is_empty() && fraction.is_empty()) {
        return None;
    }
    // The text is a sign, digits and at most one point, which `parse` reads (a value too large is infinite).
    let value = || t.parse::<f64>().ok().map(Number::Beyond);
    if t.starts_with('-') {
        return value();
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > PLACES {
        return Some(Number::TooFine);
    }
    let padding = core::iter::repeat_n(b'0', PLACES.saturating_sub(fraction.len()));
    let mut held: Option<u64> = Some(0);
    for b in whole.bytes().chain(fraction.bytes()).chain(padding) {
        held = held
            .and_then(|v| v.checked_mul(10))
            .and_then(|v| v.checked_add(u64::from(b.checked_sub(b'0')?)));
    }
    match held {
        Some(0) => Some(Number::Beyond(0.0)),
        Some(n) => Some(Number::Millionths(n)),
        None => value(),
    }
}

/// A diameter or a pitch of a designation, nanometres, or the refusal that says why it is none:
/// [`ThreadFailure::Invalid`] (`not_a_number`) for text that is no decimal number, and for more than six decimals;
/// [`ThreadFailure::OutOfRange`] for a number not above zero or too large to hold, as [`basic`] refuses it (above 0
/// and up to `up_to` millimetres).
fn length(
    what: &'static str,
    text: &str,
    not_a_number: &'static str,
    up_to: f64,
) -> crate::Result<u64> {
    match number(text) {
        Some(Number::Millionths(n)) => Ok(n),
        Some(Number::Beyond(value)) => {
            checked_in_range(what, value, 0.0, up_to)?;
            Err(SolidError::new(OP, ThreadFailure::Arithmetic { what }))
        }
        Some(Number::TooFine) => Err(invalid(SIX_DECIMALS)),
        None => Err(invalid(not_a_number)),
    }
}

/// A V's included angle, millionths of a degree, from the text after its `V`, or the refusal that says why it is
/// none.
fn angle(text: &str) -> crate::Result<u32> {
    match number(text) {
        Some(Number::Millionths(n)) => checked_angle(n),
        Some(Number::Beyond(_)) => Err(invalid(ANGLE_RANGE)),
        Some(Number::TooFine) => Err(invalid(SIX_DECIMALS)),
        None => Err(invalid(
            "a custom V thread's included angle, the number after its pitch, is not a number of degrees",
        )),
    }
}

/// An included angle in millionths of a degree when it lies from 20 to 90 degrees ([`V_ANGLE_DEGREES`]).
fn checked_angle(millionths: u64) -> crate::Result<u32> {
    let (least, most) = V_ANGLE_DEGREES;
    let range = u64::from(least) * 1_000_000..=u64::from(most) * 1_000_000;
    u32::try_from(millionths)
        .ok()
        .filter(|_| range.contains(&millionths))
        .ok_or_else(|| invalid(ANGLE_RANGE))
}

/// An angle held in millionths of a degree, degrees: the float nearest its six-place decimal (60 for the 60 000 000
/// of `V60`, 47.5 for `V47.5`), as a V's included angle is held ([`Profile::V`]).
pub fn degrees(millionths: u32) -> f64 {
    f64::from(millionths) / 1e6
}

/// A length held in nanometres, millimetres: the float nearest its six-place decimal. A thread's lengths are at
/// most 1e10 nm ([`MAX_DIAMETER_MM`]), far below 2^53, so they convert exactly before the division; a larger number
/// given to [`Thread::new`] converts to a float near it, which [`basic`] refuses.
fn mm(nanometres: u64) -> f64 {
    nanometres as f64 / 1e6
}

/// A length in millimetres held in whole nanometres, the nearest: its six-place decimal ([`PLACES`]). A length of
/// a thread is at most [`MAX_DIAMETER_MM`], 1e10 nm, which converts exactly; the conversion saturates beyond.
fn nanometres(mm: f64) -> u64 {
    (mm * 1e6).round() as u64
}

/// A number held in millionths as a designation writes it, without trailing zeros: `10`, `1.5`, `25.4`, `1.5875`.
fn millionths_text(n: u64) -> String {
    let (whole, rest) = (n / 1_000_000, n % 1_000_000);
    if rest == 0 {
        return whole.to_string();
    }
    let digits = format!("{rest:06}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// The refusal of numbers that do not make a custom thread, with why.
fn invalid(why: &'static str) -> SolidError {
    SolidError::new(OP, ThreadFailure::Invalid { why })
}

/// The refusal of a token of no profile of the list.
fn not_a_profile() -> SolidError {
    SolidError::new(OP, ThreadFailure::NotFound { what: NO_PROFILE })
}
