//! Keep literal bounds and their original spelling independent of evaluation.
use crate::{digit, digits, sign, word_char};

fn decimal(s: &str) -> Option<&str> {
    let mut tail = digits(s.strip_prefix(sign).unwrap_or(s))?;
    if tail.starts_with('.') && !tail.starts_with("..") {
        tail = digits(tail.strip_prefix('.')?)?;
    }
    if let Some(exponent) = tail.strip_prefix(['e', 'E']) {
        tail = digits(exponent.strip_prefix(sign).unwrap_or(exponent))?;
    }
    Some(tail)
}

fn factor(s: &str) -> bool {
    let name = s.trim_end_matches(digit);
    let power = &s[name.len()..];
    if !power.is_empty() && !matches!(power.parse::<u8>(), Ok(1..=12)) {
        return false;
    }
    matches!(s, "degC" | "degF" | "°C" | "°F") || crate::measure::factor(name).is_some()
}

fn factor_tail(s: &str, pd: bool) -> Option<&str> {
    let tail = s.trim_start_matches(|c| word_char(c) || matches!(c, '°' | 'µ' | 'μ' | 'Ω'));
    let name = &s[..s.len() - tail.len()];
    if pd
        && name == "fl"
        && let Some(tail) = tail.strip_prefix(" oz")
        && !tail.starts_with(word_char)
    {
        return Some(tail);
    }
    let known = if pd {
        (name == "1" && tail.starts_with('/')) || factor(name)
    } else {
        matches!(name, "mm" | "mm2" | "mm3" | "cm" | "m" | "in" | "inch" | "ft" | "deg" | "rad" | "g" | "kg")
    };
    known.then_some(tail)
}

fn unit_tail(s: &str, pd: bool) -> Option<&str> {
    let mut tail = factor_tail(s, pd)?;
    if pd {
        while let Some(rhs) = tail.strip_prefix(['/', '·']).or_else(|| {
            // A dash denotes torque only. Ordinary subtraction is an operator.
            (s.starts_with("kgf-") || s.starts_with("lbf-")).then(|| tail.strip_prefix('-')).flatten()
        }) {
            let Some(rest) = factor_tail(rhs, pd) else {
                break;
            };
            tail = rest;
        }
    }
    (s.get(..s.len() - tail.len()) != Some("1")).then_some(tail)
}

pub(super) fn prefix(s: &str, pd: bool) -> Option<(&str, &str, &str)> {
    let tail = decimal(s)?;
    let fraction = pd.then(|| tail.strip_prefix('/').and_then(digits)).flatten();
    let end = fraction.unwrap_or(tail);
    let units = end.trim_start_matches([' ', '\t']);
    if let Some(rest) = unit_tail(units, pd) {
        let number = &s[..s.len() - end.len()];
        if fraction.is_some() && quantity_value(number).is_none() {
            return None;
        }
        return Some((number, &units[..units.len() - rest.len()], rest));
    }
    (!tail.starts_with(word_char)).then_some((&s[..s.len() - tail.len()], "", tail))
}

/// Return the numeric spelling (including sign) and unit of one complete literal.
pub fn split_quantity(value: &str) -> Option<(&str, &str)> {
    split_literal(value, true)
}

pub(super) fn split_literal(value: &str, pd: bool) -> Option<(&str, &str)> {
    let (number, unit, tail) = prefix(value, pd)?;
    tail.is_empty().then_some((number, unit))
}

/// Evaluate just the number from a split quantity, including fractional lengths.
pub fn quantity_value(number: &str) -> Option<f64> {
    let (n, d) = number.split_once('/').unwrap_or((number, "1"));
    let denominator = d.parse::<f64>().ok()?;
    if !denominator.is_finite() || denominator <= 0. {
        return None;
    }
    let v = n.parse::<f64>().ok()? / denominator;
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit, parse_file};

    #[test]
    fn compound_units_are_atomic_and_arithmetic_is_separate() {
        for unit in [
            "kg/m3", "N/mm2", "kgf-cm", "lbf/in", "lb", "m/s2", "fl oz", "mL", "degC", "degF", "K", "mAh", "V", "kPa", "m2·K/W", "W/m2/K", "1/K",
            "mm4", "mm/rev", "Nms/rad", "Nm", "µm", "Ω", "g", "deg/s", "A", "kgf", "Ns/mm", "Nm/rad", "N/mm",
        ] {
            let input = format!("-2.75e-3\t{unit}");
            assert_eq!(split_quantity(&input), Some(("-2.75e-3", unit)), "{unit}");
            let src = format!("partdown 3\npart \"Unit\" {{let a = {input} / 2 + 1 {unit}}}");
            parse_file(&src).unwrap();
        }
        for bad in ["3/0 inch", "3/-5 mm", "1e-3 m0", "1 m333", "1 fl ozzy", "1 W/", "3 N/abc", "1 µ", "2 m-3", "3 m·", "1/2"] {
            assert_eq!(split_quantity(bad), None, "{bad}");
        }
        assert_eq!(prefix("8 mm/wall", true), Some(("8", "mm", "/wall")));
        assert_eq!(prefix("1/2 inch", false), Some(("1", "", "/2 inch")));
    }

    #[test]
    fn fractions_update_through_the_original_spans_only() {
        let src = "partdown 3\r\npart \"Test\" {\r\n  param width = 1/2  inch in 1/8..7/8 inch \"Width\" // ↔\r\n}";
        let edited = edit::set_literal(src, src, "width", "3/4").unwrap();
        assert_eq!(edited, src.replace("1/2", "3/4"));
        for bad in ["1/0", "0", "1/9", "1", "6/7/8", "2 mm", "1 /2", "0.4;let a = 3"] {
            assert!(edit::set_literal(src, src, "width", bad).is_err(), "{bad}");
        }
        let legacy = "solidscript 1\npart A {param ratio = 1/2 inch}";
        assert!(edit::set_literal(legacy, legacy, "ratio", "1").is_err());
    }
}
