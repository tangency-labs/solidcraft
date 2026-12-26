//! Exact rounding, as the database's Python scripts round.
//!
//! A standard prints a limit to a fixed number of decimals, and a tie (a value exactly halfway) goes one way or
//! the other by the standard's convention. The database's scripts round in a few distinct ways, and each helper
//! here reproduces one of them by construction: it works on the exact value of the number (the exact binary value
//! of an `f64`, or an exact decimal), never on a product that happens to land near a half.
//!
//! | Helper | Python expression it reproduces | Used for |
//! |---|---|---|
//! | [`py_round`] | `round(x, n)` on a float | millimetre columns, collected pitches, `as_printed` |
//! | [`py_round_int`] | `round(x)` on a float (an `int`) | micrometres in the metric scripts |
//! | [`Decimal::exact`] | `Decimal(repr(round(x, n)))` | the exact decimal a float stands for (`h28_unified.exact`, `mil_unj`) |
//! | [`Decimal::from_f64_repr`] | `Decimal(repr(x))` | |
//! | [`Decimal::quantize`] | `d.quantize(Decimal(10) ** -n, rounding=...)` | every rounding of the federal handbook's construction |
//! | [`half_up`], [`r4`] | `numlib.half_up(x, n)`, `numlib.r4(x)`: `int(x * 10**n + 0.5 + 1e-9) / 10**n` | the pipe, Whitworth and sanitary tables |
//! | [`half_even`] | `numlib.half_even(x, n)`: `float(Decimal(repr(round(x, 10))).quantize(..., ROUND_HALF_EVEN))` | the Acme tables |
//! | [`as_printed`] | `numlib.as_printed(x)`: `round(x, 4)` | fractions of an inch as drill tables print them |
//! | [`two_figures`] | `numlib.two_figures(x)` | the BA series rule |
//! | [`mm_as_written`] | `round(v * 25.4, 4)` | the millimetre columns of the limits files |
//! | [`format_g`] | `f"{x:g}"` | numbers inside generated text, such as `length_of_engagement_basis` |
//! | [`half_up_repr`] | `Decimal(repr(x)).quantize(..., ROUND_HALF_UP)` | `rule_tapdrills._rnd` |
//! | [`Decimal::quotient_half_even`] | `(Decimal(a) / Decimal(b)).quantize(..., ROUND_HALF_EVEN)` | `mil_unj`'s table I |
//! | [`Ratio::round`] | `rule_uspipe.rnd`, `rule_isopipe.rnd` on a `Fraction` | the pipe and hose rules |
//! | [`r40_step`], [`r40_value`], [`r40_printed`] | `rule_iso965.r40_step`, `rule_iso2903.r40_index` | the ISO 965-1 and ISO 2903 tolerances |
//!
//! It also holds the other small pieces of exact arithmetic the families share: the exact fraction [`Ratio`]
//! (Python's `fractions.Fraction`), the decimal exponent of a float from its text ([`decimal_exponent`]), a number
//! as whole hundredths ([`hundredths`]), and the text of inch sizes and drills ([`fraction_name`],
//! [`inch_fraction_label`], [`inch_decimal_label`], [`parse_fraction`]).
//!
//! Every function is total: a non-finite input, or one so large that the exact arithmetic would overflow, gives
//! `None`, never a panic.
//!
//! # The sign of zero
//!
//! The helpers keep the sign of a zero as Python does. [`half_up`] gives `+0.0` for a negative value that rounds
//! to zero (Python's `int(...) / k` has no negative zero), while [`py_round`], [`half_even`] and [`Decimal`] keep
//! a negative zero (`round(-0.4)` is `-0.0`, `Decimal("-0.5").quantize(Decimal(1))` is `Decimal("-0")`).
//!
//! # What is not the same as Python
//!
//! - [`Decimal`]'s text never uses an exponent (`0.0000000` where Python's `str` writes `0E-7`). The values are
//!   equal, so compare decimals by value, never their text across the two languages.
//! - The ranges are smaller: [`py_round`] takes at most [`MAX_PLACES`] decimals, [`py_round_int`] values below
//!   9.2e18, [`format_g`] magnitudes from 1e-15 to 1e15, and a [`Decimal`] at most 36 decimals and 38 digits
//!   (the result of an operation at most 28 digits, the precision of Python's default context).
//!   Outside them the helpers give `None` where Python would still give a number.

use crate::math::det;
use core::cmp::Ordering;
use core::fmt;

mod ratio;

pub(crate) use ratio::{q, Q};
pub use ratio::{Ratio, Tie};

/// The largest number of decimals the helpers accept. Python's own `round` accepts more, but no table needs them
/// and the exact arithmetic stays inside 128-bit integers up to here.
pub const MAX_PLACES: u32 = 22;

/// The largest scale a [`Decimal`] may carry.
const MAX_SCALE: u32 = 36;

/// Splits a finite `f64` into its sign, an integer mantissa below 2^53 and a power of two, so that
/// `x = ±mantissa * 2^exponent` exactly.
fn decompose(x: f64) -> (bool, u64, i32) {
    let bits = x.to_bits();
    let negative = bits >> 63 == 1;
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    if biased == 0 {
        (negative, fraction, -1074)
    } else {
        (negative, fraction | (1u64 << 52), biased - 1075)
    }
}

/// `10^n` as a `u128`, or `None` when it does not fit.
fn pow10(n: u32) -> Option<u128> {
    10u128.checked_pow(n)
}

/// `numerator / denominator` rounded to the nearest integer, a tie going to the even integer.
fn divide_half_even(numerator: u128, denominator: u128) -> Option<u128> {
    if denominator == 0 {
        return None;
    }
    let q = numerator.checked_div(denominator)?;
    let r = numerator.checked_rem(denominator)?;
    let twice = r.checked_mul(2)?;
    let up = match twice.cmp(&denominator) {
        Ordering::Greater => true,
        Ordering::Equal => q % 2 == 1,
        Ordering::Less => false,
    };
    if up {
        q.checked_add(1)
    } else {
        Some(q)
    }
}

/// `|x| * 10^n` rounded half to even on the exact binary value of `x`, for any `n` (negative divides).
/// `None` when the exact arithmetic would leave 128 bits.
fn scaled_half_even(x: f64, n: i32) -> Option<u128> {
    if !x.is_finite() {
        return None;
    }
    let (_, mantissa, exponent) = decompose(x);
    if mantissa == 0 {
        return Some(0);
    }
    let mut numerator = u128::from(mantissa);
    let mut denominator: u128 = 1;
    if n >= 0 {
        numerator = numerator.checked_mul(pow10(n.unsigned_abs())?)?;
    } else {
        denominator = denominator.checked_mul(pow10(n.unsigned_abs())?)?;
    }
    if exponent >= 0 {
        let shift = exponent.unsigned_abs();
        if shift >= 128 || numerator.leading_zeros() <= shift {
            return None;
        }
        numerator <<= shift;
    } else {
        let shift = exponent.unsigned_abs();
        if denominator.leading_zeros() < shift {
            // The divisor, denominator * 2^shift, is 2^128 or more, above every numerator: the quotient is below
            // one and rounds to one only above its half, denominator * 2^(shift - 1) (a tie goes to the even 0).
            // A half that leaves 128 bits is above every numerator too.
            let half = shift - 1;
            let above = denominator.leading_zeros() >= half && numerator > denominator << half;
            return Some(u128::from(above));
        }
        denominator <<= shift;
    }
    divide_half_even(numerator, denominator)
}

/// The decimal text of `±digits * 10^-places`, such as `-0.0016` for (true, 16, 4).
fn decimal_text(negative: bool, digits: u128, places: u32) -> String {
    let mut s = digits.to_string();
    let places = places as usize;
    if s.len() <= places {
        let pad = places + 1 - s.len();
        s = "0".repeat(pad) + &s;
    }
    let point = s.len() - places;
    let (whole, fraction) = s.split_at_checked(point).unwrap_or((s.as_str(), ""));
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(whole);
    if places > 0 {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// The shortest text that reads back as `x`, as Python's `repr` chooses it, in plain digits as Rust's `Display`
/// writes a float (`0.0001`, never `1e-04`). `None` for a value that is not finite.
///
/// Both take, of the shortest texts that read back as `x`, the one nearest to its exact binary value. Of two as
/// near, Python's `repr` (David Gay's `dtoa`) takes the one whose last digit is even and `Display` the one farther
/// from zero: the float 101065508335255.125 is `101065508335255.12` in Python and `101065508335255.13` in
/// `Display`. Such a tie is turned to the even text (`even_neighbour`); every other text is `Display`'s.
fn repr_text(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    let text = format!("{x}");
    Some(even_neighbour(x, &text).unwrap_or(text))
}

/// The text one unit in the last place from `text`, the shortest text of `x`, when the two tie as `repr_text`
/// says: `text` ends in an odd digit, the exact value of `x` lies halfway between the two, and the neighbour
/// also reads back as `x`. `None` otherwise.
///
/// With `D` the digits of `text` and `p` its decimals, the halfway point is `(2D ± 1) / (2^(p+1) 5^p)`, and `x`
/// is `odd * 2^e`, `odd` the odd part of its mantissa. The two are equal when the powers of two cancel
/// (`e + p + 1 = 0`) and `odd * 5^p` is `2D ± 1`; as `2D + 1` is below 2 * 10^17 (a shortest text has at most 17
/// digits), a tie has at most 24 decimals, and a whole number is never one.
fn even_neighbour(x: f64, text: &str) -> Option<String> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = body.split_once('.')?;
    let places = u32::try_from(fraction.len()).ok().filter(|&p| p <= 24)?;
    let mut digits: u128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        if !b.is_ascii_digit() {
            return None;
        }
        digits = digits.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    if digits % 2 == 0 {
        return None;
    }
    let (_, mantissa, exponent) = decompose(x);
    let zeros = mantissa.trailing_zeros();
    let odd = u128::from(mantissa.checked_shr(zeros)?);
    let power = exponent
        .checked_add(i32::try_from(zeros).ok()?)?
        .checked_add(i32::try_from(places).ok()?)?
        .checked_add(1)?;
    if power != 0 {
        return None;
    }
    let k = odd.checked_mul(5u128.checked_pow(places)?)?;
    let twice = digits.checked_mul(2)?;
    let neighbour = if k.checked_add(1)? == twice {
        digits.checked_sub(1)?
    } else if twice.checked_add(1)? == k {
        digits.checked_add(1)?
    } else {
        return None;
    };
    let candidate = decimal_text(negative, neighbour, places);
    (candidate.parse::<f64>().ok()? == x).then_some(candidate)
}

/// Python's `round(x, ndigits)` on a float.
///
/// Python rounds the exact binary value of `x` to `ndigits` decimals, a tie going to the even digit (a tie can
/// only happen when the binary value is exactly halfway, as 0.125 is), and returns the float nearest to that
/// decimal. This does the same: the rounding is done on the exact value with integers, and the decimal is turned
/// into the nearest `f64` by Rust's correctly rounded parser. `None` for a non-finite `x` (Python returns it
/// unchanged) or for `ndigits` above [`MAX_PLACES`].
pub fn py_round(x: f64, ndigits: u32) -> Option<f64> {
    if !x.is_finite() || ndigits > MAX_PLACES {
        return None;
    }
    let (negative, _, exponent) = decompose(x);
    if exponent >= 0 {
        return Some(x); // already a whole number
    }
    let q = scaled_half_even(x, i32::try_from(ndigits).ok()?)?;
    decimal_text(negative, q, ndigits).parse::<f64>().ok()
}

/// Python's `round(x)` with no digits: the nearest integer, a tie going to the even one. `None` for a non-finite
/// `x` or one outside the range of `i64`.
pub fn py_round_int(x: f64) -> Option<i64> {
    if !x.is_finite() || x.abs() >= 9.2e18 {
        return None;
    }
    let q = i64::try_from(scaled_half_even(x, 0)?).ok()?;
    if x.is_sign_negative() {
        q.checked_neg()
    } else {
        Some(q)
    }
}

/// The powers of ten that an `f64` holds exactly.
fn pow10_f64(n: u32) -> Option<f64> {
    const P: [f64; 23] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
        1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    ];
    P.get(n as usize).copied()
}

/// `numlib.half_up(x, places)`: `int(x * 10**places + 0.5 + 1e-9) / 10**places`.
///
/// The expression is evaluated in the same order with the same floats, `int()` is a truncation toward zero, and
/// the final division of two whole numbers is correctly rounded in both languages (Python's `int / int` and an
/// IEEE division of two exactly held whole numbers give the same float). A tie goes up for positive numbers, and
/// so does a scaled value within 1e-9 below the half, as in the script. `None` for a non-finite `x`.
pub fn half_up(x: f64, places: u32) -> Option<f64> {
    if !x.is_finite() {
        return None;
    }
    let k = pow10_f64(places)?;
    let t = (x * k + 0.5 + 1e-9).trunc();
    if !t.is_finite() {
        return None;
    }
    // Python's int() has no negative zero: int(-0.4) is 0, and 0 / k is +0.0.
    if t == 0.0 {
        return Some(0.0);
    }
    Some(t / k)
}

/// `numlib.r4(x)`: four decimals, a tie going up (see [`half_up`]).
pub fn r4(x: f64) -> Option<f64> {
    half_up(x, 4)
}

/// `numlib.half_even(x, places)`:
/// `float(Decimal(repr(round(x, 10))).quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_EVEN))`.
pub fn half_even(x: f64, places: u32) -> Option<f64> {
    Decimal::exact(x, 10)?
        .quantize(places, Rounding::HalfEven)?
        .to_f64()
}

/// `numlib.as_printed(x)`: `round(x, 4)`, a fraction of an inch as drill tables print it.
pub fn as_printed(x: f64) -> Option<f64> {
    py_round(x, 4)
}

/// The decimal exponent of the first significant digit of a positive finite `x`, from the shortest text that
/// reads back as `x` (Python's `repr`; Rust's `{:e}` writes the same digits). This is `floor(log10(x))` worked out
/// without a floating logarithm, so it is the same on every platform, wasm included. `None` for a value that is
/// not finite; for zero it is 0 and for a negative value the exponent of its magnitude, so a caller that needs a
/// positive value checks it first.
pub fn decimal_exponent(x: f64) -> Option<i32> {
    if !x.is_finite() {
        return None;
    }
    let text = format!("{x:e}");
    let (_, e) = text.split_once('e')?;
    e.parse::<i32>().ok()
}

/// `numlib.two_figures(x)` for a positive `x`: two significant digits, a tie going up:
/// `k = 10 ** (1 - math.floor(math.log10(x))); int(x * k + 0.5 + 1e-9) / k`.
///
/// The steps are Python's:
/// - `floor(log10(x))` is the decimal exponent of `x` (see the note below);
/// - for a non-negative exponent `e`, `10 ** e` is a Python int: `x * k` turns it into the float nearest to
///   `10^e`, and `int(...) / k` divides two integers, correctly rounded. Here both are read from the decimal
///   texts `1e{e}` and `{t}e-{e}`, which Rust's parser rounds correctly;
/// - for a negative exponent, `10 ** e` is the float `pow(10.0, e)`, which a correctly rounded `pow` makes the
///   float nearest to `10^e`. Here that float is read from the text `1e{e}`, so no platform `pow` is used.
///
/// Note: the exponent is taken from the shortest decimal of `x`, not from a floating `log10`. Python's
/// `math.log10` is the C library's, which is exact at the powers of ten on the usual platforms, so the two agree
/// there. Just below a power of ten (`999.9999999999999`) a floating `log10` may round up to the power; the
/// result is then the same two figures either way, because the scaled value rounds to that power.
///
/// `None` for a non-finite or non-positive `x`, where Python raises (`10 ** e` too large for a float, below about
/// 1e-308), and where Python's result is infinite (from about 1.75e308 up).
pub fn two_figures(x: f64) -> Option<f64> {
    if !x.is_finite() || x <= 0.0 {
        return None;
    }
    let e = 1i32.checked_sub(decimal_exponent(x)?)?;
    let k: f64 = format!("1e{e}").parse().ok()?;
    if !k.is_finite() || k == 0.0 {
        return None;
    }
    let t = (x * k + 0.5 + 1e-9).trunc();
    if !t.is_finite() || !(0.0..1e15).contains(&t) {
        return None;
    }
    let v: f64 = if e >= 0 {
        // int / int: the exact quotient t / 10^e, correctly rounded.
        let whole = t as u64; // a whole number from 0 to 1e15, checked above
        format!("{whole}e-{e}").parse().ok()?
    } else {
        t / k
    };
    // Python gives inf for the largest floats (18 / 1e-307); a helper here never gives a value that is not finite.
    v.is_finite().then_some(v)
}

/// A length in inches in millimetres as the limits files write it: `round(v * 25.4, 4)` (see [`py_round`]).
pub fn mm_as_written(inches: f64) -> Option<f64> {
    py_round(inches * 25.4, 4)
}

/// Python's `format(x, "g")` (also `f"{x:g}"`): six significant digits, the exact value rounded half to even,
/// trailing zeros removed, and the exponent form below 1e-4 and from 1e6 up (`1e-05`, `1.5e+06`).
/// `None` for a non-finite value and for magnitudes outside 1e-15 to 1e15.
pub fn format_g(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    let negative = x.is_sign_negative();
    let sign = if negative { "-" } else { "" };
    if x == 0.0 {
        return Some(format!("{sign}0"));
    }
    let a = x.abs();
    if !(1e-15..1e15).contains(&a) {
        return None;
    }
    let mut e = det::log10(a).floor() as i32;
    for _ in 0..4 {
        let q = scaled_half_even(a, 5 - e)?;
        if q >= 1_000_000 {
            e += 1;
            continue;
        }
        if q < 100_000 {
            e -= 1;
            continue;
        }
        let digits = q.to_string();
        return Some(format!("{sign}{}", render_g(&digits, e)));
    }
    None
}

/// Six significant digits `digits` with the decimal exponent `e` of the first, as `%g` writes them.
fn render_g(digits: &str, e: i32) -> String {
    let trim = |s: &str| s.trim_end_matches('0').to_string();
    if (-4..6).contains(&e) {
        if e >= 0 {
            let cut = (e as usize + 1).min(digits.len());
            let (whole, fraction) = digits.split_at_checked(cut).unwrap_or((digits, ""));
            let fraction = trim(fraction);
            if fraction.is_empty() {
                whole.to_string()
            } else {
                format!("{whole}.{fraction}")
            }
        } else {
            let zeros = "0".repeat((-e - 1) as usize);
            format!("0.{zeros}{}", trim(digits))
        }
    } else {
        let (first, rest) = digits.split_at_checked(1).unwrap_or((digits, ""));
        let rest = trim(rest);
        let mantissa = if rest.is_empty() {
            first.to_string()
        } else {
            format!("{first}.{rest}")
        };
        let exp_sign = if e < 0 { '-' } else { '+' };
        format!("{mantissa}e{exp_sign}{:02}", e.unsigned_abs())
    }
}

/// `Decimal(repr(x)).quantize(Decimal(10) ** -places, rounding=ROUND_HALF_UP)` as a float: `x` rounded half away
/// from zero through its shortest decimal (`rule_tapdrills._rnd`), so that 81.5 goes to 82 and 0.125 to 0.13 at two
/// places. `None` for a value that is not finite or whose digits do not fit a [`Decimal`].
pub fn half_up_repr(x: f64, places: u32) -> Option<f64> {
    Decimal::from_f64_repr(x)?
        .quantize(places, Rounding::HalfUp)?
        .to_f64()
}

/// A number of millimetres as whole hundredths, when it is one within 1e-9 mm (as `build_limits.band_for` compares
/// a pitch and `metric::find_in` matches a size): 1.25 is 125, 0.7 is 70, 1.255 is `None`. `None` for a value that
/// is not finite and positive, or above a million millimetres, and for a value that is no whole hundredth above
/// zero (below 0.005 mm, which would otherwise match 0 within 1e-9 mm).
pub fn hundredths(x: f64) -> Option<u32> {
    if !(x.is_finite() && x > 0.0 && x <= 1.0e6) {
        return None;
    }
    let u = (x * 100.0).round();
    // u is at most 1e8, so it fits a u32 exactly.
    let n = u as u32;
    (n > 0 && (f64::from(n) / 100.0 - x).abs() < 1e-9).then_some(n)
}

// ---------------------------------------------------------------------------------------------------------------
// The R40 series of preferred numbers (ISO 3)
// ---------------------------------------------------------------------------------------------------------------

/// The R40 series of ISO 3 from 100 to 950 (`rule_iso965.R40`; `rule_iso2903.R40` holds the same numbers as 1.00
/// to 9.50). Step k of the series is `R40[k mod 40]` times ten to the power `k div 40 - 2`, so step 0 is 1, step 40
/// is 10 and step 80 is 100.
pub const R40: [u16; 40] = [
    100, 106, 112, 118, 125, 132, 140, 150, 160, 170, 180, 190, 200, 212, 224, 236, 250, 265, 280,
    300, 315, 335, 355, 375, 400, 425, 450, 475, 500, 530, 560, 600, 630, 670, 710, 750, 800, 850,
    900, 950,
];

/// The two-digit form ISO 965-1's tables print below 100 micrometres for the R40 numbers whose third digit is not
/// zero (`rule_iso965.TWO_DIGIT`): 106 is printed 105 (10.5, 1.05), 236 is printed 240 (24), and so on.
pub const R40_TWO_DIGIT: [(u16, u16); 14] = [
    (106, 105),
    (112, 110),
    (118, 120),
    (132, 130),
    (212, 210),
    (224, 220),
    (236, 240),
    (265, 260),
    (315, 320),
    (335, 340),
    (355, 360),
    (375, 380),
    (425, 420),
    (475, 480),
];

/// `digits * 10^exponent` as the nearest `f64` (read from its decimal text, so it is exact where a float can be).
/// `None` where that is not a normal float above zero: an R40 number is never zero, and below about 2.2e-308 the
/// float could not tell neighbouring R40 numbers apart (the text `100e-53687093` reads as 0).
fn decimal_f64(digits: u16, exponent: i32) -> Option<f64> {
    format!("{digits}e{exponent}")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_normal() && *v > 0.0)
}

/// The R40 step k as the `f64` nearest to its exact value (`rule_iso965.step_value`; the values of
/// `rule_iso2903.SERIES`, `round(v * 10 ** e, 4)`, are the same floats): step 0 is 1, step 80 is 100. `None` where
/// the value is not a normal float above zero (below about 2.2e-308 or above about 1.8e308).
pub fn r40_value(step: i32) -> Option<f64> {
    let digits = *R40.get(usize::try_from(step.checked_rem_euclid(40)?).ok()?)?;
    decimal_f64(digits, step.checked_div_euclid(40)?.checked_sub(2)?)
}

/// The R40 step k as ISO 965-1's tables print it (`rule_iso965.printed`): the R40 number from 100 up, its two-digit
/// form ([`R40_TWO_DIGIT`]) below, so step 55 (23.6) is printed 24.
pub fn r40_printed(step: i32) -> Option<f64> {
    let decade = step.checked_div_euclid(40)?;
    let digits = *R40.get(usize::try_from(step.checked_rem_euclid(40)?).ok()?)?;
    let shown = if decade >= 2 {
        digits
    } else {
        R40_TWO_DIGIT
            .iter()
            .find(|(a, _)| *a == digits)
            .map_or(digits, |(_, b)| *b)
    };
    decimal_f64(shown, decade.checked_sub(2)?)
}

/// Where [`r40_step`] puts a value that lies on the boundary between two R40 numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum R40Tie {
    /// To the larger number (`rule_iso965.r40_step`: "a tie goes up"). The value is compared with the boundary
    /// itself: x >= sqrt(a b) goes up.
    Larger,
    /// To the smaller number (`rule_iso2903.r40_index`: Python's `min` keeps the first of two equal distances). The
    /// value's square is compared with the product: x x > a b goes up.
    Smaller,
}

/// The R40 step nearest to `x` by ratio: the step k whose value a satisfies sqrt(a' a) <= x < sqrt(a a''), a' and
/// a'' its neighbours, a value on a boundary going as `tie` says. `None` for a value that is not finite and
/// positive, and where a step of `x`'s decade or the next step is not a normal float above zero (from 1e308 up, and
/// below 1e-307).
///
/// The scripts compare `|log(a / x)|` with `|log(b / x)|`. Here the decade comes from the number's text
/// ([`decimal_exponent`]) and the comparison is made on the values without a logarithm, so the step is the same on
/// every platform. The two ways of [`R40Tie`] are the two scripts' comparisons, each as the family that uses it was
/// written; they can differ only for a value within a unit in the last place of a boundary, which no value of the
/// tables comes near (the trapezoidal test `rule_values_are_far_from_every_rounding_boundary` and the metric test of
/// the rule's margins show it).
///
/// The values are compared scaled by one power of two that brings `x` near 1. That moves no rounding of a product
/// or a root (the digits of a float do not depend on its exponent), but keeps the products of a far decade inside
/// the range of a float: 1.06e200 x 1.12e200 is infinite and 1.06e-200 x 1.12e-200 is zero, while the step of
/// 1.11e200 is the step of 1.11, 8000 steps on.
pub fn r40_step(x: f64, tie: R40Tie) -> Option<i32> {
    if !(x.is_finite() && x > 0.0) {
        return None;
    }
    let e = decimal_exponent(x)?;
    let base = e.checked_mul(40)?;
    // The largest step of x's decade not above x; the decade's first step is 10^e, which is not above x.
    let mut k = base;
    for i in 1..40 {
        let step = base.checked_add(i)?;
        if r40_value(step)? <= x {
            k = step;
        }
    }
    let up = k.checked_add(1)?;
    let (a, b) = (r40_value(k)?, r40_value(up)?);
    // x is a normal float (a is one and not above it): 2^-(exponent + 52) brings it between 1 and 2, or between 2
    // and 4 at the top of the range, where that power would not be a normal float.
    let (_, _, exponent) = decompose(x);
    let s = pow2(exponent.checked_add(52)?.checked_neg()?.max(-1022))?;
    let (x, a, b) = (x * s, a * s, b * s);
    let goes_up = match tie {
        R40Tie::Larger => x >= (a * b).sqrt(),
        R40Tie::Smaller => x * x > a * b,
    };
    Some(if goes_up { up } else { k })
}

/// 2^n as an `f64` for the normal powers of two, n from -1022 to 1023, which a float holds exactly.
fn pow2(n: i32) -> Option<f64> {
    u64::try_from(n.checked_add(1023)?)
        .ok()
        .filter(|b| (1..=2046).contains(b))
        .map(|b| f64::from_bits(b << 52))
}

// ---------------------------------------------------------------------------------------------------------------
// Inch sizes and drills as text
// ---------------------------------------------------------------------------------------------------------------

/// The ten-thousandths of an inch in a sixteenth.
const SIXTEENTH: u32 = 625;

fn gcd_u32(a: u32, b: u32) -> u32 {
    let (mut a, mut b) = (a, b);
    // At most about 50 steps for 32-bit numbers.
    for _ in 0..64 {
        // `None` once b is 0, when a is the greatest common divisor.
        let Some(r) = a.checked_rem(b) else { break };
        (a, b) = (b, r);
    }
    a
}

/// A size of a whole number of sixteenths of an inch as a fraction in lowest terms: `1/4`, `5`, and a whole number
/// with a fraction written with `separator` between them (`1 1/8` with `" "`, `1-1/8` with `"-"`), as the families'
/// designations write it. `None` for a size (in ten-thousandths of an inch) that is not a whole number of
/// sixteenths.
pub fn inch_fraction_label(ten_thousandths: u32, separator: &str) -> Option<String> {
    if ten_thousandths % SIXTEENTH != 0 {
        return None;
    }
    let s = ten_thousandths / SIXTEENTH;
    let (whole, rest) = (s / 16, s % 16);
    if rest == 0 {
        return Some(whole.to_string());
    }
    let g = gcd_u32(rest, 16).max(1);
    let frac = format!("{}/{}", rest.checked_div(g)?, 16u32.checked_div(g)?);
    Some(if whole == 0 {
        frac
    } else {
        format!("{whole}{separator}{frac}")
    })
}

/// A size in ten-thousandths of an inch as a decimal: `3.590` when `places` is 3 and the fourth place is zero, four
/// places otherwise (`0.5313`, and `3.5900` when `places` is 4).
pub fn inch_decimal_label(ten_thousandths: u32, places: u32) -> String {
    let whole = ten_thousandths / 10000;
    let rest = ten_thousandths % 10000;
    if places == 3 && rest % 10 == 0 {
        format!("{whole}.{:03}", rest / 10)
    } else {
        format!("{whole}.{rest:04}")
    }
}

/// A whole number and a proper fraction (`1-1/8`, `1 1/8`, `1/2`, spaces around the parts allowed) in units of
/// 1/`scale`, when it is a whole number of them: `parse_fraction("1 1/8", 10000)` is 11250 and
/// `parse_fraction("2 1/2", 4)` is 10. `None` for anything else: no fraction, a zero or improper fraction (`0/4`,
/// `5/4`), a value that is not a whole number of units (`1/3` in ten-thousandths) or that leaves a `u32`, and a zero scale.
/// A fraction in higher terms reads as its value (`1250000/5000000` as `1/4`).
pub fn parse_fraction(text: &str, scale: u32) -> Option<u32> {
    if scale == 0 {
        return None;
    }
    let (num, den) = text.split_once('/')?;
    let (whole, num) = match num.trim().rsplit_once([' ', '-']) {
        Some((w, n)) => (w.trim().parse::<u32>().ok()?, n),
        None => (0, num),
    };
    let num: u32 = num.trim().parse().ok()?;
    let den: u32 = den.trim().parse().ok()?;
    if den == 0 || num == 0 || num >= den {
        return None;
    }
    // In 64 bits, which hold the product of two `u32`: the part is below the scale, as the fraction is below one.
    let part = u64::from(num).checked_mul(u64::from(scale))?;
    let den = u64::from(den);
    if part.checked_rem(den)? != 0 {
        return None;
    }
    whole
        .checked_mul(scale)?
        .checked_add(u32::try_from(part.checked_div(den)?).ok()?)
}

/// `numlib.fraction_name(v)`: the name of a drill of `v` inches as a fraction of 64ths in lowest terms (`17/64`,
/// `1-25/32`, `2`) when `v` is within 0.00006 in of a whole number of 64ths printed to four places
/// (`numlib.sixty_fourth`); `None` otherwise and for a value that is not positive and finite.
pub fn fraction_name(v: f64) -> Option<String> {
    let k = py_round_int(v * 64.0)?;
    let printed = py_round(k as f64 / 64.0, 4)?;
    if (printed - v).abs() >= 6e-5 || k <= 0 {
        return None;
    }
    let (mut num, mut den) = (k, 64i64);
    while num % 2 == 0 && den > 1 {
        num /= 2;
        den /= 2;
    }
    let (whole, rest) = (num.checked_div(den)?, num.checked_rem(den)?);
    Some(match (whole, rest) {
        (w, 0) => w.to_string(),
        (0, r) => format!("{r}/{den}"),
        (w, r) => format!("{w}-{r}/{den}"),
    })
}

/// How [`Decimal::quantize`] takes a value that lies between two steps. The names are those of Python's
/// `decimal` module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// `ROUND_HALF_EVEN`: to the nearest step, a tie to the even digit.
    HalfEven,
    /// `ROUND_HALF_UP`: to the nearest step, a tie away from zero.
    HalfUp,
    /// `ROUND_CEILING`: toward plus infinity.
    Ceiling,
    /// `ROUND_FLOOR`: toward minus infinity.
    Floor,
    /// `ROUND_DOWN`: toward zero.
    Down,
    /// `ROUND_UP`: away from zero.
    Up,
}

/// An exact decimal number, `coefficient * 10^-scale`, as Python's `decimal.Decimal` holds one.
///
/// Addition, subtraction and multiplication are exact, as they are in Python within the 28 significant digits of
/// its default context. A result of more digits is `None`, where Python would round it (in a sum, difference or
/// product) or raise `InvalidOperation` (in a quantize). Parsing and [`Decimal::from_f64_repr`] are exact at any
/// length that fits, as Python's constructor is. Two decimals compare by value, so 0.30 equals
/// 0.3 and -0 equals 0, as in Python.
///
/// A zero carries a sign, as in Python: `Decimal("-0.0")`, `-0.4` quantized to no decimals, and the product of a
/// negative number and zero are negative zeros. A zero sum or difference is negative only where Python's rule
/// makes it so (a sum of two negative terms). [`Decimal::to_f64`] gives `-0.0` for a negative zero.
#[derive(Clone, Copy, Debug)]
pub struct Decimal {
    coefficient: i128,
    scale: u32,
    /// The sign: for a value other than zero the sign of the coefficient, for zero whether it is `-0`.
    negative: bool,
}

/// The significant digits of Python's default decimal context (`decimal.getcontext().prec`).
pub const PYTHON_DECIMAL_DIGITS: u32 = 28;

/// The decimal when its coefficient has at most [`PYTHON_DECIMAL_DIGITS`] digits; `None` otherwise, where Python
/// would round a sum, difference or product to 28 digits, or raise `InvalidOperation` in a quantize.
fn in_context(d: Decimal) -> Option<Decimal> {
    const LIMIT: u128 = 10u128.pow(PYTHON_DECIMAL_DIGITS);
    (d.coefficient.unsigned_abs() < LIMIT).then_some(d)
}

/// A decimal whose sign is the coefficient's, or `zero_is_negative` when the coefficient is zero.
const fn signed(coefficient: i128, scale: u32, zero_is_negative: bool) -> Decimal {
    let negative = if coefficient == 0 {
        zero_is_negative
    } else {
        coefficient < 0
    };
    Decimal {
        coefficient,
        scale,
        negative,
    }
}

impl Decimal {
    /// Zero.
    pub const ZERO: Decimal = Decimal {
        coefficient: 0,
        scale: 0,
        negative: false,
    };

    /// `coefficient * 10^-scale`; `None` when the scale is above 36.
    pub const fn new(coefficient: i128, scale: u32) -> Option<Decimal> {
        if scale > MAX_SCALE {
            None
        } else {
            Some(signed(coefficient, scale, false))
        }
    }

    /// Whether the sign is negative, a negative zero included.
    pub const fn is_sign_negative(self) -> bool {
        self.negative
    }

    /// The coefficient (the digits as a whole number).
    pub const fn coefficient(self) -> i128 {
        self.coefficient
    }

    /// The number of decimals the value carries.
    pub const fn scale(self) -> u32 {
        self.scale
    }

    /// `Decimal("...")` for plain decimal text such as `0.0016`, `-12`, `.5`: no exponent, no spaces.
    pub fn parse(text: &str) -> Option<Decimal> {
        let (negative, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        let (whole, fraction) = match body.split_once('.') {
            Some((w, f)) => (w, f),
            None => (body, ""),
        };
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        if !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let scale = u32::try_from(fraction.len()).ok()?;
        if scale > MAX_SCALE {
            return None;
        }
        // A negative value is built below zero, so that the text of `i128::MIN` reads back.
        let mut c: i128 = 0;
        for b in whole.bytes().chain(fraction.bytes()) {
            let digit = i128::from(b - b'0');
            c = c.checked_mul(10)?;
            c = if negative {
                c.checked_sub(digit)?
            } else {
                c.checked_add(digit)?
            };
        }
        Some(signed(c, scale, negative))
    }

    /// `Decimal(repr(x))`: the decimal of the shortest text that reads back as `x`.
    ///
    /// The digits are those Python's `repr` writes: the shortest that read back as `x`, of several as short the
    /// nearest to the exact value, and of two as near the one whose last digit is even (101065508335255.125 is
    /// 101065508335255.12, where Rust's `Display` writes 101065508335255.13). `None` for a non-finite `x` or one
    /// whose digits do not fit (beyond about 1e38, or below 1e-36).
    pub fn from_f64_repr(x: f64) -> Option<Decimal> {
        Decimal::parse(&repr_text(x)?)
    }

    /// `Decimal(repr(round(x, places)))`: the exact decimal a float stands for at `places` decimals.
    ///
    /// The scripts use it with 12 places (`h28_unified.exact`, `mil_unj`) and 10 (`numlib.half_even`) so that a
    /// half is a real half: 0.3 x 0.0055 is 0.0016499999999999998 in floating point, and 0.00165 here.
    pub fn exact(x: f64, places: u32) -> Option<Decimal> {
        Decimal::from_f64_repr(py_round(x, places)?)
    }

    /// The coefficient at a larger scale.
    fn rescaled(self, scale: u32) -> Option<i128> {
        let up = scale.checked_sub(self.scale)?;
        let f = i128::try_from(pow10(up)?).ok()?;
        self.coefficient.checked_mul(f)
    }

    /// Both coefficients at the larger of the two scales.
    fn aligned(self, other: Decimal) -> Option<(i128, i128, u32)> {
        let scale = self.scale.max(other.scale);
        Some((self.rescaled(scale)?, other.rescaled(scale)?, scale))
    }

    /// `self + other`, exactly. A zero sum is negative only when both terms are (Python's rule).
    pub fn checked_add(self, other: Decimal) -> Option<Decimal> {
        let (a, b, scale) = self.aligned(other)?;
        in_context(signed(
            a.checked_add(b)?,
            scale,
            self.negative && other.negative,
        ))
    }

    /// `self - other`, exactly. A zero difference is negative only when `self` is negative and `other` is not.
    pub fn checked_sub(self, other: Decimal) -> Option<Decimal> {
        let (a, b, scale) = self.aligned(other)?;
        in_context(signed(
            a.checked_sub(b)?,
            scale,
            self.negative && !other.negative,
        ))
    }

    /// `self * other`, exactly. A zero product is negative when exactly one factor is.
    pub fn checked_mul(self, other: Decimal) -> Option<Decimal> {
        let scale = self.scale.checked_add(other.scale)?;
        if scale > MAX_SCALE {
            return None;
        }
        in_context(signed(
            self.coefficient.checked_mul(other.coefficient)?,
            scale,
            self.negative != other.negative,
        ))
    }

    /// `self.quantize(Decimal(10) ** -places, rounding=...)`: the value at exactly `places` decimals. The sign is
    /// kept, so a negative value that rounds to zero is a negative zero, as in Python.
    pub fn quantize(self, places: u32, rounding: Rounding) -> Option<Decimal> {
        if places > MAX_SCALE {
            return None;
        }
        if places >= self.scale {
            return in_context(signed(self.rescaled(places)?, places, self.negative));
        }
        let step = i128::try_from(pow10(self.scale - places)?).ok()?;
        let q = self.coefficient.checked_div(step)?; // toward zero
        let r = self.coefficient.checked_rem(step)?; // the sign of the coefficient
        if r == 0 {
            return in_context(signed(q, places, self.negative));
        }
        let negative = self.coefficient < 0;
        let twice = r.unsigned_abs().checked_mul(2)?;
        let half = twice.cmp(&step.unsigned_abs());
        let away = match rounding {
            Rounding::HalfEven => {
                half == Ordering::Greater || (half == Ordering::Equal && q % 2 != 0)
            }
            Rounding::HalfUp => half != Ordering::Less,
            Rounding::Ceiling => !negative,
            Rounding::Floor => negative,
            Rounding::Down => false,
            Rounding::Up => true,
        };
        let coefficient = if !away {
            q
        } else if negative {
            q.checked_sub(1)?
        } else {
            q.checked_add(1)?
        };
        in_context(signed(coefficient, places, self.negative))
    }

    /// `(self / divisor).quantize(Decimal(10) ** -places, rounding=ROUND_HALF_EVEN)` for a dividend that is not
    /// negative and a positive divisor, exactly (`mil_unj`'s table I: a multiple of the pitch, `Decimal(k) /
    /// Decimal(n)`). `None` for a negative dividend, a divisor that is not positive, a quotient of more than
    /// [`PYTHON_DECIMAL_DIGITS`] digits at `places` (where Python's quantize raises `InvalidOperation`), or where
    /// the exact arithmetic leaves 128 bits.
    ///
    /// Python divides to 28 significant digits first and rounds that quotient. The two agree whenever the 28-digit
    /// quotient does not round onto a tie at `places` that the exact quotient is not: that needs a run of about
    /// twenty zeros or nines in the quotient's expansion, which a quotient by a denominator below 10^20 cannot have
    /// (a run of k zeros after a nonzero remainder r needs r 10^k below the denominator). The UNJ family divides by
    /// a number of threads per inch of at most 1000 with at most twelve decimals, so its denominator is below 10^16.
    pub fn quotient_half_even(self, divisor: Decimal, places: u32) -> Option<Decimal> {
        if self.coefficient < 0 || divisor.coefficient <= 0 {
            return None;
        }
        let numerator = u128::try_from(self.coefficient)
            .ok()?
            .checked_mul(10u128.checked_pow(divisor.scale.checked_add(places)?)?)?;
        let denominator = u128::try_from(divisor.coefficient)
            .ok()?
            .checked_mul(10u128.checked_pow(self.scale)?)?;
        let q = divide_half_even(numerator, denominator)?;
        in_context(Decimal::new(i128::try_from(q).ok()?, places)?)
    }

    /// `float(self)`: the nearest `f64` (`-0.0` for a negative zero).
    pub fn to_f64(self) -> Option<f64> {
        let v = self.to_string().parse::<f64>().ok()?;
        v.is_finite().then_some(v)
    }
}

impl fmt::Display for Decimal {
    /// The plain decimal text, with as many decimals as the scale (`0.0160`, `-0.00`), as Python's `str` writes a
    /// decimal of ordinary size. It never uses an exponent.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&decimal_text(
            self.negative,
            self.coefficient.unsigned_abs(),
            self.scale,
        ))
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Decimal {}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    /// By value, exactly, for every pair (a negative zero equals zero).
    fn cmp(&self, other: &Self) -> Ordering {
        // The coefficient of the decimal with fewer decimals is scaled up to the other's scale. When that
        // overflows, its magnitude is above i128::MAX, so above the other's, and its sign decides.
        let beyond = |d: &Decimal| {
            if d.coefficient < 0 {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        };
        if self.scale <= other.scale {
            match self.rescaled(other.scale) {
                Some(a) => a.cmp(&other.coefficient),
                None => beyond(self),
            }
        } else {
            match other.rescaled(self.scale) {
                Some(b) => self.coefficient.cmp(&b),
                None => beyond(other).reverse(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::parse(s).unwrap()
    }

    #[test]
    fn py_round_takes_the_exact_binary_value() {
        // 2.675 is 2.67499999999999982236431605997495353221893310546875 in binary: Python gives 2.67.
        assert_eq!(py_round(2.675, 2), Some(2.67));
        // 0.125 and 0.375 are exact halves: the tie goes to the even digit.
        assert_eq!(py_round(0.125, 2), Some(0.12));
        assert_eq!(py_round(0.375, 2), Some(0.38));
        assert_eq!(py_round(2.5, 0), Some(2.0));
        assert_eq!(py_round(-0.125, 2), Some(-0.12));
        // 25.4 x 0.073 is 1.8541999999999998 in floating point; four places give 1.8542.
        assert_eq!(py_round(0.073 * 25.4, 4), Some(1.8542));
        assert_eq!(py_round(1e300, 4), Some(1e300));
        assert_eq!(py_round(f64::NAN, 4), None);
        assert_eq!(py_round(f64::INFINITY, 4), None);
        assert_eq!(py_round(1.0, 99), None);
        assert_eq!(py_round(5e-324, 4), Some(0.0));
    }

    #[test]
    fn py_round_int_is_half_even() {
        assert_eq!(py_round_int(0.5), Some(0));
        assert_eq!(py_round_int(1.5), Some(2));
        assert_eq!(py_round_int(-2.5), Some(-2));
        assert_eq!(py_round_int(2.4999999999999996), Some(2));
        assert_eq!(py_round_int(f64::NAN), None);
        assert_eq!(py_round_int(1e30), None);
    }

    #[test]
    fn exact_makes_a_half_a_half() {
        // 0.3 * 0.0055 is 0.0016499999999999998 as a float; at twelve places it is the decimal 0.00165.
        let x = Decimal::exact(0.3 * 0.0055, 12).unwrap();
        assert_eq!(x, d("0.00165"));
        assert_eq!(x.quantize(4, Rounding::HalfEven).unwrap(), d("0.0016"));
        assert_eq!(x.quantize(4, Rounding::HalfUp).unwrap(), d("0.0017"));
        // 0.004850 is a tie at four places: even gives 0.0048.
        assert_eq!(
            d("0.004850").quantize(4, Rounding::HalfEven).unwrap(),
            d("0.0048")
        );
        assert_eq!(
            d("0.004950").quantize(4, Rounding::HalfEven).unwrap(),
            d("0.0050")
        );
        assert_eq!(
            d("-0.00485").quantize(4, Rounding::HalfEven).unwrap(),
            d("-0.0048")
        );
        assert_eq!(
            d("-0.00485").quantize(4, Rounding::HalfUp).unwrap(),
            d("-0.0049")
        );
    }

    #[test]
    fn quantize_modes() {
        let x = d("1.23451");
        assert_eq!(x.quantize(4, Rounding::Ceiling).unwrap(), d("1.2346"));
        assert_eq!(x.quantize(4, Rounding::Floor).unwrap(), d("1.2345"));
        assert_eq!(
            d("-1.23451").quantize(4, Rounding::Ceiling).unwrap(),
            d("-1.2345")
        );
        assert_eq!(
            d("-1.23451").quantize(4, Rounding::Floor).unwrap(),
            d("-1.2346")
        );
        assert_eq!(
            d("-1.23459").quantize(4, Rounding::Down).unwrap(),
            d("-1.2345")
        );
        assert_eq!(d("1.23441").quantize(4, Rounding::Up).unwrap(), d("1.2345"));
        // Quantizing up adds zeros and keeps the value.
        let y = d("0.3").quantize(4, Rounding::HalfEven).unwrap();
        assert_eq!((y.coefficient(), y.scale()), (3000, 4));
        assert_eq!(y.to_string(), "0.3000");
    }

    #[test]
    fn decimal_arithmetic_is_exact_and_checked() {
        assert_eq!(d("0.1").checked_add(d("0.2")).unwrap(), d("0.3"));
        assert_eq!(
            d("1.95").checked_mul(d("0.004850")).unwrap(),
            d("0.0094575")
        );
        assert_eq!(
            d("0.6234").checked_sub(d("0.0016")).unwrap().to_f64(),
            Some(0.6218)
        );
        let big = Decimal::new(i128::MAX, 0).unwrap();
        assert_eq!(big.checked_add(d("1")), None);
        assert_eq!(big.checked_mul(d("2")), None);
        assert_eq!(Decimal::new(1, 99), None);
        assert_eq!(Decimal::parse("1e5"), None);
        assert_eq!(Decimal::parse(""), None);
        assert_eq!(Decimal::parse("-"), None);
        assert_eq!(Decimal::parse("."), None);
        assert_eq!(Decimal::parse("1.2.3"), None);
        assert_eq!(
            Decimal::parse("99999999999999999999999999999999999999999"),
            None
        );
        assert_eq!(Decimal::from_f64_repr(f64::NAN), None);
        assert_eq!(Decimal::from_f64_repr(1e300), None);
        assert_eq!(Decimal::from_f64_repr(0.1).unwrap(), d("0.1"));
        // Python's 28 digits: Decimal('1E25').quantize(Decimal('0.001')) raises InvalidOperation (29 digits), and a
        // product of 29 digits would be rounded.
        assert_eq!(
            d("10000000000000000000000000").quantize(3, Rounding::HalfEven),
            None
        );
        assert!(d("1000000000000000000000000")
            .quantize(3, Rounding::HalfEven)
            .is_some());
        assert_eq!(half_even(1e26, 3), None);
        assert_eq!(d("99999999999999").checked_mul(d("999999999999999")), None);
        assert!(d("9999999999999")
            .checked_mul(d("999999999999999"))
            .is_some());
        assert_eq!(d("0.30"), d("0.3"));
        assert!(d("-1") < d("0.001"));
    }

    #[test]
    fn half_up_is_the_numlib_expression() {
        assert_eq!(r4(0.12345), Some(0.1235));
        assert_eq!(r4(0.21875), Some(0.2188));
        // 1e-9 is added after scaling: a value 1e-9 of a unit below the half does not reach it
        assert_eq!(r4(0.123449999), Some(0.1234));
        // the float 0.3 * 0.0055 times 10000 is 16.499999999999996; the added 1e-9 takes it up
        assert_eq!(r4(0.3 * 0.0055), Some(0.0017));
        assert_eq!(r4(0.12344), Some(0.1234));
        assert_eq!(half_up(f64::NAN, 4), None);
        assert_eq!(half_up(1.0, 40), None);
        assert_eq!(half_up(1e300, 22), None);
    }

    #[test]
    fn half_even_is_the_numlib_expression() {
        assert_eq!(half_even(0.21875, 4), Some(0.2188));
        assert_eq!(half_even(0.23125, 4), Some(0.2312));
        assert_eq!(half_even(f64::INFINITY, 4), None);
    }

    #[test]
    fn as_printed_and_two_figures() {
        assert_eq!(as_printed(5.0 / 32.0), Some(0.1562));
        assert_eq!(as_printed(3.0 / 32.0), Some(0.0938));
        assert_eq!(two_figures(0.0345), Some(0.035));
        assert_eq!(two_figures(6.0), Some(6.0));
        assert_eq!(two_figures(1234.0), Some(1200.0));
        assert_eq!(two_figures(0.0), None);
        assert_eq!(two_figures(-1.0), None);
        assert_eq!(two_figures(f64::NAN), None);
        // Python raises OverflowError: 10 ** 325 is too large for a float.
        assert_eq!(two_figures(1e-320), None);
        assert_eq!(two_figures(5e-324), None);
        // Python gives inf.
        assert_eq!(two_figures(f64::MAX), None);
        // Each value as python -I gives numlib.two_figures' expression for it.
        for (x, want) in [
            (1000.0, 1000.0),
            (0.001, 0.001),
            (100.0, 100.0),
            (999.9999999999999, 1000.0),
            (0.0009999999999999998, 0.001),
            (1e-5, 1e-5),
            (0.000125, 0.00013),
            (1e-25, 1e-25),
            (3.45e-30, 3.5e-30),
            (1e300, 1e300),
        ] {
            assert_eq!(two_figures(x), Some(want), "{x}");
        }
    }

    #[test]
    fn the_sign_of_zero_is_pythons() {
        // int(-1.5 + 0.5 + 1e-9) / 1 is 0 / 1, which is +0.0 in Python.
        let z = half_up(-1.5, 0).unwrap();
        assert!(z == 0.0 && z.is_sign_positive());
        let z = half_up(-0.125, 1).unwrap();
        assert!(z == 0.0 && z.is_sign_positive());
        assert_eq!(half_up(-1.56, 1), Some(-1.5));
        // Decimal('-0.5').quantize(Decimal(1), rounding=ROUND_HALF_EVEN) is Decimal('-0'): float -0.0.
        for (x, n) in [(-0.5, 0), (-0.125, 0), (-0.0, 2), (-1e-5, 2)] {
            let z = half_even(x, n).unwrap();
            assert!(z == 0.0 && z.is_sign_negative(), "{x} {n}");
        }
        let z = py_round(-0.4, 0).unwrap();
        assert!(z == 0.0 && z.is_sign_negative());
        let nz = d("-0.0");
        assert!(nz.is_sign_negative() && nz == Decimal::ZERO);
        assert_eq!(nz.to_string(), "-0.0");
        assert!(nz.to_f64().unwrap().is_sign_negative());
        assert_eq!(
            d("-0.00001")
                .quantize(2, Rounding::HalfEven)
                .unwrap()
                .to_string(),
            "-0.00"
        );
        assert_eq!(
            d("-0.004")
                .quantize(2, Rounding::Ceiling)
                .unwrap()
                .to_string(),
            "-0.00"
        );
        assert!(Decimal::exact(-0.0, 12).unwrap().is_sign_negative());
        assert!(Decimal::from_f64_repr(-0.0).unwrap().is_sign_negative());
        // Python: -0 + 0 is 0, -0 + -0 is -0, 1 - 1 is 0, -0 - 0 is -0, -1 * 0 is -0, -1 * -0 is 0.
        assert!(!nz.checked_add(d("0")).unwrap().is_sign_negative());
        assert!(nz.checked_add(d("-0")).unwrap().is_sign_negative());
        assert!(!d("1").checked_sub(d("1")).unwrap().is_sign_negative());
        assert!(nz.checked_sub(d("0")).unwrap().is_sign_negative());
        assert!(d("-1").checked_mul(d("0")).unwrap().is_sign_negative());
        assert!(!d("-1").checked_mul(d("-0")).unwrap().is_sign_negative());
    }

    #[test]
    fn decimals_compare_exactly_near_the_limits() {
        let max = Decimal::new(i128::MAX, 0).unwrap();
        let max_less_one = Decimal::new(i128::MAX - 1, 0).unwrap();
        let min = Decimal::new(i128::MIN, 0).unwrap();
        let small_big = Decimal::new(i128::MAX, 36).unwrap(); // 170.14...
        let small_big_negative = Decimal::new(i128::MIN + 1, 36).unwrap(); // -170.14...
        let tiny = Decimal::new(1, 36).unwrap();
        assert!(max > max_less_one);
        assert_ne!(max, max_less_one);
        assert!(Decimal::new(171, 0).unwrap() > small_big);
        assert!(Decimal::new(170, 0).unwrap() < small_big);
        assert!(Decimal::new(-171, 0).unwrap() < small_big_negative);
        assert!(Decimal::new(-170, 0).unwrap() > small_big_negative);
        assert!(max > small_big && min < small_big_negative);
        assert!(max > tiny && tiny > Decimal::ZERO);
        // Different values never compare equal, and the order is transitive.
        let xs = [
            max,
            max_less_one,
            min,
            small_big,
            small_big_negative,
            tiny,
            Decimal::ZERO,
            d("170"),
            d("-171"),
        ];
        for a in xs {
            for b in xs {
                if a == b {
                    assert_eq!(a.to_string(), b.to_string());
                }
                for c in xs {
                    if a < b && b < c {
                        assert!(a < c);
                    }
                }
            }
        }
    }

    #[test]
    fn mm_as_written_rounds_the_product() {
        assert_eq!(mm_as_written(0.6234), Some(15.8344));
        assert_eq!(mm_as_written(0.073), Some(1.8542));
        assert_eq!(mm_as_written(f64::NAN), None);
    }

    // Moved here with `r40_step`, `r40_value` and `r40_printed` from the metric family (`r40_steps_round_by_ratio`)
    // and with the R40 rounding of the trapezoidal family.
    #[test]
    fn r40_steps_round_by_ratio() {
        assert_eq!(r40_value(80), Some(100.0));
        assert_eq!(r40_value(0), Some(1.0));
        assert_eq!(r40_printed(80 - 40 + 15), Some(24.0)); // 23.6 printed as 24
        assert_eq!(r40_printed(80 + 15), Some(236.0));
        // 102.96 is the boundary between 100 and 106.
        assert_eq!(r40_step(102.95, R40Tie::Larger), Some(80));
        assert_eq!(r40_step(102.97, R40Tie::Larger), Some(81));
        assert_eq!(r40_step(100.0, R40Tie::Larger), Some(80));
        assert_eq!(r40_step(97.5, R40Tie::Larger), Some(80)); // sqrt(95 * 100) = 97.47
        assert_eq!(r40_step(97.4, R40Tie::Larger), Some(79));
        assert_eq!(r40_step(f64::NAN, R40Tie::Larger), None);
        assert_eq!(r40_step(0.0, R40Tie::Larger), None);
        // 1.03 squared is 1.0609, above 1 x 1.06: the larger; 1.029 the smaller.
        assert_eq!(r40_step(1.03, R40Tie::Smaller), Some(1));
        assert_eq!(r40_step(1.029, R40Tie::Smaller), Some(0));
        assert_eq!(r40_step(116.0, R40Tie::Smaller), Some(83));
        assert_eq!(r40_step(-1.0, R40Tie::Smaller), None);
        assert_eq!(r40_step(f64::INFINITY, R40Tie::Smaller), None);
        assert_eq!(r40_step(f64::MAX, R40Tie::Larger), None);
        // The series 1, 1.06, ... 9500 of `rule_iso2903.SERIES` is the floats nearest to the decimals.
        for i in 0..200 {
            let hundredths = u64::from(*R40.get(i % 40).unwrap()) * 10u64.pow((i / 40) as u32);
            assert_eq!(r40_value(i as i32), Some(hundredths as f64 / 100.0), "{i}");
        }
    }

    // Moved here with `quotient_half_even` from the UNJ family.
    #[test]
    fn quotient_rounds_exactly() {
        let q = |a: &str, b: &str, p| d(a).quotient_half_even(d(b), p);
        assert_eq!(q("0.18042", "12", 5), Decimal::parse("0.01504")); // the tie 0.015035 goes to even
        assert_eq!(q("0.649519", "4.5", 6), Decimal::parse("0.144338"));
        assert_eq!(q("1", "0", 4), None);
        assert_eq!(q("-1", "3", 4), None);
        // Python's 28 digits: (Decimal(10**28) / Decimal(1)).quantize(Decimal(1)) raises InvalidOperation, as
        // Decimal(1) / Decimal(3) quantized to 30 places does; 28 digits are a quotient.
        assert_eq!(q("10000000000000000000000000000", "1", 0), None);
        assert_eq!(q("1", "3", 30), None);
        assert_eq!(
            q("9999999999999999999999999999", "1", 0),
            Decimal::parse("9999999999999999999999999999")
        );
    }

    #[test]
    fn decimal_exponent_is_read_from_the_text() {
        assert_eq!(decimal_exponent(1.0), Some(0));
        assert_eq!(decimal_exponent(999.9999999999999), Some(2));
        assert_eq!(decimal_exponent(1000.0), Some(3));
        assert_eq!(decimal_exponent(0.0046), Some(-3));
        assert_eq!(decimal_exponent(5e-324), Some(-324));
        assert_eq!(decimal_exponent(f64::NAN), None);
        assert_eq!(decimal_exponent(f64::NEG_INFINITY), None);
    }

    #[test]
    fn half_up_repr_and_hundredths() {
        assert_eq!(half_up_repr(81.5, 0), Some(82.0));
        assert_eq!(half_up_repr(0.125, 2), Some(0.13));
        assert_eq!(half_up_repr(-0.125, 2), Some(-0.13));
        assert_eq!(half_up_repr(f64::NAN, 2), None);
        assert_eq!(half_up_repr(1e300, 2), None);
        assert_eq!(hundredths(1.25), Some(125));
        assert_eq!(hundredths(0.7), Some(70));
        assert_eq!(hundredths(1.255), None);
        assert_eq!(hundredths(0.0), None);
        assert_eq!(hundredths(-1.0), None);
        assert_eq!(hundredths(1e7), None);
        assert_eq!(hundredths(f64::NAN), None);
    }

    #[test]
    fn inch_sizes_as_text() {
        assert_eq!(inch_fraction_label(11250, " ").as_deref(), Some("1 1/8"));
        assert_eq!(inch_fraction_label(11250, "-").as_deref(), Some("1-1/8"));
        assert_eq!(inch_fraction_label(2500, "-").as_deref(), Some("1/4"));
        assert_eq!(inch_fraction_label(50000, " ").as_deref(), Some("5"));
        assert_eq!(inch_fraction_label(3900, " "), None);
        assert_eq!(inch_decimal_label(35900, 3), "3.590");
        assert_eq!(inch_decimal_label(35900, 4), "3.5900");
        assert_eq!(inch_decimal_label(5313, 3), "0.5313");
        assert_eq!(parse_fraction("1 1/8", 10000), Some(11250));
        assert_eq!(parse_fraction("1-1/8", 10000), Some(11250));
        assert_eq!(parse_fraction("2 1/2", 4), Some(10));
        assert_eq!(parse_fraction("1/3", 10000), None);
        assert_eq!(parse_fraction("5/4", 4), None);
        assert_eq!(parse_fraction("0/4", 4), None);
        assert_eq!(parse_fraction("1/0", 4), None);
        assert_eq!(parse_fraction("4294967295 1/2", 10000), None);
        assert_eq!(parse_fraction("12", 4), None);
        assert_eq!(parse_fraction("1/2", 0), None);
        // A fraction in higher terms reads as its value, though its numerator times the scale leaves a u32.
        assert_eq!(parse_fraction("1250000/5000000", 10000), Some(2500));
        assert_eq!(parse_fraction("1 1250000/5000000", 10000), Some(12500));
        assert_eq!(
            parse_fraction("4294967294/4294967295", u32::MAX),
            Some(4294967294)
        );
        assert_eq!(parse_fraction("1250001/5000000", 10000), None);
    }

    // `numlib.fraction_name`, moved here from the tap drill family.
    #[test]
    fn fraction_names() {
        assert_eq!(fraction_name(0.2656).as_deref(), Some("17/64"));
        assert_eq!(fraction_name(1.7812).as_deref(), Some("1-25/32"));
        assert_eq!(fraction_name(2.0).as_deref(), Some("2"));
        assert_eq!(fraction_name(0.201), None);
        assert_eq!(fraction_name(0.0), None);
        assert_eq!(fraction_name(-0.25), None);
        assert_eq!(fraction_name(f64::NAN), None);
        assert_eq!(fraction_name(1e300), None);
    }

    // Every helper moved here from a family is total: hostile numbers and text give `None` or a finite answer.
    #[test]
    fn shared_helpers_take_hostile_input() {
        let numbers = [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            0.0,
            -0.0,
            -1.0,
            f64::MIN_POSITIVE,
            5e-324,
            1e-300,
            0.5,
            1.0,
            9_007_199_254_740_993.0,
            1e300,
            f64::MAX,
            f64::MIN,
        ];
        for x in numbers {
            let _ = decimal_exponent(x);
            assert!(half_up_repr(x, 4).is_none_or(f64::is_finite));
            assert!(half_up_repr(x, u32::MAX).is_none());
            let _ = hundredths(x);
            for tie in [R40Tie::Larger, R40Tie::Smaller] {
                if let Some(k) = r40_step(x, tie) {
                    assert!(r40_value(k).is_some_and(f64::is_finite), "{x:e}");
                }
            }
            let _ = fraction_name(x);
            let _ = Ratio::from_f64_repr(x);
            if let Some(dd) = Decimal::from_f64_repr(x) {
                let _ = dd.quotient_half_even(dd, 4);
                let _ = dd.quotient_half_even(dd, u32::MAX);
            }
        }
        for k in [i32::MIN, -100_000, -1, 0, 1, 80, 100_000, i32::MAX] {
            assert!(r40_value(k).is_none_or(f64::is_finite));
            assert!(r40_printed(k).is_none_or(f64::is_finite));
        }
        for u in [0, 1, 625, 9999, 10000, u32::MAX - 1, u32::MAX] {
            let _ = inch_fraction_label(u, " ");
            let _ = inch_decimal_label(u, 3);
            let _ = inch_decimal_label(u, u32::MAX);
        }
        for text in [
            "",
            " ",
            "/",
            "1/",
            "/2",
            "1//2",
            "-1/2",
            "1 -1/2",
            "0/0",
            "\u{0}",
            "4294967295/4294967296",
            "\u{1F600}/2",
        ] {
            for scale in [0, 1, 4, 10000, u32::MAX] {
                let _ = parse_fraction(text, scale);
            }
            let _ = Ratio::parse(text);
        }
    }

    #[test]
    fn format_g_is_pythons() {
        for (x, want) in [
            (0.09375, "0.09375"),
            (0.0625, "0.0625"),
            (1.0, "1"),
            (12.0, "12"),
            (0.25, "0.25"),
            (2.5, "2.5"),
            (1.234567, "1.23457"),
            (1.234565, "1.23456"), // a tie in decimal, but the binary value lies below the half
            (0.125, "0.125"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (123456.0, "123456"),
            (1234567.0, "1.23457e+06"),
            (999999.5, "1e+06"),
            (-0.5, "-0.5"),
            (0.0, "0"),
        ] {
            assert_eq!(format_g(x).as_deref(), Some(want), "{x}");
        }
        assert_eq!(format_g(2.5000005).as_deref(), Some("2.5"));
        assert_eq!(format_g(f64::NAN), None);
        assert_eq!(format_g(1e20), None);
        assert_eq!(format_g(1e-20), None);
    }

    /// Every power of ten of `half_up`'s table: 0.6 units of the last place rounds up to one unit, at every place
    /// from 0 to 22, so a wrong power at any place moves the result; 23 places is refused.
    #[test]
    fn half_up_at_every_place() {
        for n in 0..=22u32 {
            let x: f64 = format!("6e-{}", n + 1).parse().unwrap();
            let one: f64 = format!("1e-{n}").parse().unwrap();
            assert_eq!(half_up(x, n), Some(one), "{n}");
            assert_eq!(half_up(0.4 * one, n), Some(0.0), "{n}");
        }
        assert_eq!(half_up(1.0, 23), None);
    }

    /// The edges of the exact rounding: a whole number comes back unchanged; a value so small that its binary
    /// exponent is -127 or below is still rounded on its exact value, though its divisor is 2^127 or more: at 22
    /// places 5.1e-23 (a numerator of about 2^126.03 over 2^127) rounds to 1e-22, and 3e-23 (2^125.3 over 2^127) and
    /// 2.6e-23 (2^126.06 over 2^128) round to zero. Every value here is what Python's `round` gives.
    #[test]
    fn py_round_at_its_edges() {
        assert_eq!(py_round(4503599627370497.0, 2), Some(4503599627370497.0));
        assert_eq!(py_round(1e22, 22), Some(1e22));
        assert_eq!(py_round(3e-23, 22), Some(0.0));
        assert_eq!(py_round(-3e-23, 22), Some(-0.0));
        assert_eq!(py_round(6e-23, 22), Some(1e-22));
        assert_eq!(py_round(1e-30, 22), Some(0.0));
        assert_eq!(py_round(1.5e-22, 22), Some(1e-22)); // its binary value lies below the half, as Python gives
        assert_eq!(py_round_int(3e-23), Some(0));
        assert_eq!(py_round(5.1e-23, 22), Some(1e-22));
        assert_eq!(py_round(-5.1e-23, 22), Some(-1e-22));
        assert_eq!(py_round(2.6e-23, 22), Some(0.0));
        assert_eq!(py_round(-2.6e-23, 22), Some(-0.0));
    }

    /// A size label in ten-thousandths: the whole inches are ten thousand ten-thousandths.
    #[test]
    fn inch_decimal_labels() {
        assert_eq!(inch_decimal_label(10000, 4), "1.0000");
        assert_eq!(inch_decimal_label(9999, 4), "0.9999");
        assert_eq!(inch_decimal_label(35900, 3), "3.590");
        assert_eq!(inch_decimal_label(35900, 4), "3.5900");
        assert_eq!(inch_decimal_label(5313, 3), "0.5313");
        assert_eq!(inch_decimal_label(240_000, 3), "24.000");
    }

    /// The shortest text of a float as Python's `repr` writes it: of two shortest texts as near to the float, the
    /// one whose last digit is even, so the decimal and the fraction of a stored number are Python's. Each float
    /// here lies halfway between two shortest texts that both read back as it. The even one is nearer to zero for
    /// the first four, where Rust's `Display` writes the other (`101065508335255.13`), and farther for the others.
    #[test]
    fn repr_ties_go_to_the_even_digit() {
        for (x, want) in [
            (101065508335255.125, "101065508335255.12"),
            (-101065508335255.125, "-101065508335255.12"),
            (16348450985886.0625, "16348450985886.062"),
            (1063402172872233.25, "1063402172872233.2"),
            (16348450985886.1875, "16348450985886.188"),
            (1063402172872233.75, "1063402172872233.8"),
        ] {
            let got = Decimal::from_f64_repr(x).unwrap();
            assert_eq!(got.to_string(), want, "{x}");
            assert_eq!(Ratio::from_f64_repr(x), Ratio::parse(want), "{x}");
        }
        assert_eq!(
            Ratio::from_f64_repr(101065508335255.125),
            Ratio::new(2526637708381378, 25)
        );
        // No tie: the one nearest text, whatever its last digit.
        assert_eq!(Decimal::from_f64_repr(0.3).unwrap().to_string(), "0.3");
        assert_eq!(Decimal::from_f64_repr(2.675).unwrap().to_string(), "2.675");
        assert_eq!(Ratio::from_f64_repr(2.675), Ratio::new(107, 40));
    }

    /// The text of every decimal reads back as it, the coefficients `i128::MIN` and `i128::MAX` at the smallest and
    /// the largest scale included; a coefficient beyond either end is refused.
    #[test]
    fn decimal_text_reads_back_at_the_limits() {
        for c in [i128::MIN, i128::MIN + 1, -1, 0, 1, i128::MAX] {
            for scale in [0, MAX_SCALE] {
                let x = Decimal::new(c, scale).unwrap();
                let back = Decimal::parse(&x.to_string()).unwrap();
                assert_eq!((back.coefficient(), back.scale()), (c, scale), "{x}");
                assert_eq!(back.is_sign_negative(), x.is_sign_negative(), "{x}");
            }
        }
        assert_eq!(
            Decimal::parse("-170141183460469231731687303715884105729"),
            None
        );
        assert_eq!(
            Decimal::parse("170141183460469231731687303715884105728"),
            None
        );
        assert_eq!(
            Decimal::parse("-170.141183460469231731687303715884105729"),
            None
        );
    }

    /// Far from 1 the products of neighbouring R40 numbers leave the range of a float (1.06e200 x 1.12e200 is
    /// infinite, 1.06e-200 x 1.12e-200 is zero); the step is still the step of the same digits near 1, so many
    /// decades on, up to the ends of the range.
    #[test]
    fn r40_steps_far_from_one() {
        for tie in [R40Tie::Larger, R40Tie::Smaller] {
            assert_eq!(r40_step(1.11, tie), Some(2));
            assert_eq!(r40_step(1.06e200, tie), Some(8001));
            assert_eq!(r40_step(1.11e200, tie), Some(8002));
            assert_eq!(r40_step(1.06e-200, tie), Some(-7999));
            assert_eq!(r40_step(1.11e-200, tie), Some(-7998));
            assert_eq!(r40_step(9.9e307, tie), Some(12320));
            assert_eq!(r40_step(1.03e-307, tie), Some(-12279));
            assert_eq!(r40_step(1e-307, tie), Some(-12280));
            assert_eq!(r40_step(1e308, tie), None);
            assert_eq!(r40_step(9.99e-308, tie), None);
        }
    }
}
