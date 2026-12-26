//! Partdown quantities. Base lengths use mm, angles radians, masses kg.
//! Keep angle separate even when SI would treat it as dimensionless.
use super::generator::{Value, finite};
type Result<T> = std::result::Result<T, &'static str>;
pub(super) type D = [i8; 6];
const SCALAR: D = [0; 6];
const ANGLE: D = [0, 0, 0, 1, 0, 0];
const TEMP: D = [0, 0, 0, 0, 1, 0];
const TAU: f64 = std::f64::consts::TAU;

#[derive(Clone, Copy, Debug)]
pub(super) struct Measure {
    pub(super) n: f64,
    powers: D,
    absolute: bool,
}
fn unit(name: &str) -> Option<(f64, D)> {
    Some(match name {
        "1" => (1., SCALAR),
        "m" => (1000., [1, 0, 0, 0, 0, 0]),
        "in" | "inch" => (25.4, [1, 0, 0, 0, 0, 0]),
        "ft" => (304.8, [1, 0, 0, 0, 0, 0]),
        "yd" => (914.4, [1, 0, 0, 0, 0, 0]),
        "mil" | "thou" => (0.0254, [1, 0, 0, 0, 0, 0]),
        "L" | "l" => (1e6, [3, 0, 0, 0, 0, 0]),
        "fl oz" => (29573.5295625, [3, 0, 0, 0, 0, 0]),
        "gal" => (3785411.784, [3, 0, 0, 0, 0, 0]),
        "s" => (1., [0, 0, 1, 0, 0, 0]),
        "min" => (60., [0, 0, 1, 0, 0, 0]),
        "h" | "hr" => (3600., [0, 0, 1, 0, 0, 0]),
        "Hz" => (1., [0, 0, -1, 0, 0, 0]),
        "rpm" => (TAU / 60., [0, 0, -1, 1, 0, 0]),
        "rad" => (1., ANGLE),
        "deg" | "°" => (TAU / 360., ANGLE),
        "rev" => (TAU, ANGLE),
        "K" => (1., TEMP),
        "g" => (0.001, [0, 1, 0, 0, 0, 0]),
        "lb" => (0.45359237, [0, 1, 0, 0, 0, 0]),
        "oz" => (0.028349523125, [0, 1, 0, 0, 0, 0]),
        "t" => (1000., [0, 1, 0, 0, 0, 0]),
        "N" => (1e3, [1, 1, -2, 0, 0, 0]),
        "kgf" => (9806.65, [1, 1, -2, 0, 0, 0]),
        "lbf" => (4448.2216152605, [1, 1, -2, 0, 0, 0]),
        "J" | "Nm" => (1e6, [2, 1, -2, 0, 0, 0]),
        "Nmm" => (1e3, [2, 1, -2, 0, 0, 0]),
        "Nms" => (1e6, [2, 1, -1, 0, 0, 0]),
        "Ns" => (1e3, [1, 1, -1, 0, 0, 0]),
        "Nmm2" => (1e3, [3, 1, -2, 0, 0, 0]),
        "Pa" => (1e-3, [-1, 1, -2, 0, 0, 0]),
        "bar" => (100., [-1, 1, -2, 0, 0, 0]),
        "psi" => (6.894757293168, [-1, 1, -2, 0, 0, 0]),
        "W" => (1e6, [2, 1, -3, 0, 0, 0]),
        "Wh" => (3.6e9, [2, 1, -2, 0, 0, 0]),
        "A" => (1., [0, 0, 0, 0, 0, 1]),
        "Ah" => (3600., [0, 0, 1, 0, 0, 1]),
        "V" => (1e6, [2, 1, -3, 0, 0, -1]),
        "Ω" | "ohm" => (1e6, [2, 1, -3, 0, 0, -2]),
        "F" => (1e-6, [-2, -1, 4, 0, 0, 2]),
        "C" => (1., [0, 0, 1, 0, 0, 1]),
        _ => return None,
    })
}
pub(super) fn factor(s: &str) -> Option<(f64, D)> {
    if let Some(u) = unit(s) {
        return Some(u);
    }
    for (prefix, scale) in [
        ("P", 1e15),
        ("T", 1e12),
        ("G", 1e9),
        ("M", 1e6),
        ("k", 1e3),
        ("h", 1e2),
        ("da", 1e1),
        ("d", 1e-1),
        ("c", 1e-2),
        ("m", 1e-3),
        ("µ", 1e-6),
        ("μ", 1e-6),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
    ] {
        if let Some((f, powers)) = s.strip_prefix(prefix).filter(|&u| u != "1").and_then(unit) {
            return Some((scale * f, powers));
        }
    }
    None
}
fn combine(mut a: D, b: D, factor: i8) -> Result<D> {
    for (i, power) in a.iter_mut().enumerate() {
        *power = b[i].checked_mul(factor).and_then(|u| power.checked_add(u)).filter(|v| v.unsigned_abs() <= 64).ok_or("dimension overflow")?;
    }
    Ok(a)
}
impl Measure {
    pub(super) fn new(n: f64, unit: &str, difference: bool) -> Result<Self> {
        let mut value = Self { n: finite(n)?, powers: SCALAR, absolute: false };
        if unit.is_empty() {
            return Ok(value);
        }
        if unit == "K" {
            value.powers = TEMP;
            value.absolute = !difference;
            return Ok(value);
        }
        if matches!(unit, "degC" | "degF" | "°C" | "°F") {
            value.powers = TEMP;
            value.absolute = !difference;
            if unit.ends_with('F') {
                value.n = finite((n - if difference { 0. } else { 32. }) * 5. / 9.)?;
            }
            if !difference {
                value.n = finite(value.n + 273.15)?;
            }
            return Ok(value);
        }
        if unit.len() > 128 {
            return Err("unit too long");
        }
        let mut sign = 1;
        for token in unit.split_inclusive(['/', '·', '-']) {
            let f = token.trim_end_matches(['/', '·', '-']);
            let (base, exp) = if f == "1" || factor(f).is_some() {
                (f, 1)
            } else {
                let base = f.trim_end_matches(|c: char| c.is_ascii_digit());
                let e = f[base.len()..].parse::<i8>().ok().filter(|e| (1..=12).contains(e)).ok_or("unknown unit or power")?;
                (base, e)
            };
            let (scale, powers) = factor(base).ok_or("unsupported unit")?;
            value.powers = combine(value.powers, powers, exp * sign)?;
            value.n = finite(value.n * libm::pow(scale, (exp * sign) as f64))?;
            sign = if token.ends_with('/') { -1 } else { 1 };
        }
        if unit.ends_with(['/', '·', '-']) {
            return Err("incomplete unit");
        }
        Ok(value)
    }
    pub(super) fn expression(self) -> Result<Value> {
        finite(self.n)?;
        Ok(match self.powers {
            [d, 0, 0, 0, 0, 0] => Value::Number(self.n, d),
            ANGLE => Value::Angle(self.n),
            _ => Value::Dimensional(self),
        })
    }
    pub(super) fn same(self, other: Self) -> bool {
        self.powers == other.powers && self.absolute == other.absolute
    }
    pub(super) fn compatible(self, other: Self) -> Result<(Self, Self)> {
        if self.same(other) {
            return Ok((self, other));
        }
        if self.powers == SCALAR && self.n == 0. && matches!(other.powers, [1, 0, 0, 0, 0, 0] | ANGLE) {
            return Ok((Self { n: 0., ..other }, other));
        }
        if other.powers == SCALAR && other.n == 0. && matches!(self.powers, [1, 0, 0, 0, 0, 0] | ANGLE) {
            return Ok((self, Self { n: 0., ..self }));
        }
        Err("incompatible dimensions")
    }
    pub(super) fn with(self, n: f64) -> Result<Value> {
        Self { n, ..self }.expression()
    }
    pub(super) fn sqrt(mut self) -> Result<Value> {
        if self.absolute || self.powers.iter().any(|n| n % 2 != 0) {
            return Err("square root requires even dimension powers");
        }
        for e in &mut self.powers {
            *e /= 2;
        }
        self.with(libm::sqrt(self.n))
    }
    pub(super) fn convert(self, unit: &str) -> Result<f64> {
        let zero = Self::new(0., unit, !self.absolute)?;
        let one = Self::new(1., unit, !self.absolute)?;
        if self.powers != one.powers {
            return Err("incompatible dimensions");
        }
        finite((self.n - zero.n) / (one.n - zero.n))
    }
}
impl Value {
    pub(super) fn measure(&self) -> Result<Measure> {
        Ok(match self {
            Self::Number(n, d) => Measure { n: *n, powers: [*d, 0, 0, 0, 0, 0], absolute: false },
            Self::Angle(n) => Measure { n: *n, powers: ANGLE, absolute: false },
            Self::Dimensional(m) => *m,
            Self::List(_) => return Err("expected a quantity"),
        })
    }
}
pub(super) fn arithmetic(a: &Value, op: &str, b: &Value) -> Result<Value> {
    let (mut a, b) = (a.measure()?, b.measure()?);
    match op {
        "+" | "-" => {
            if a.powers != b.powers {
                if b.powers == SCALAR && b.n == 0. {
                    return a.expression();
                }
                if a.powers == SCALAR && a.n == 0. && !b.absolute {
                    return b.with(if op == "+" { b.n } else { -b.n });
                }
                return Err("incompatible dimensions");
            }
            if op == "+" {
                if a.absolute && b.absolute {
                    return Err("cannot add two absolute temperatures");
                }
                a.absolute |= b.absolute;
                a.n += b.n;
            } else {
                if !a.absolute && b.absolute {
                    return Err("absolute temperature cannot be subtracted from an interval");
                }
                a.absolute &= !b.absolute;
                a.n -= b.n;
            }
        }
        "*" | "/" if !a.absolute && !b.absolute => {
            if op == "/" && b.n == 0. {
                return Err("division by zero");
            }
            a.powers = combine(a.powers, b.powers, if op == "*" { 1 } else { -1 })?;
            a.n = if op == "*" { a.n * b.n } else { a.n / b.n };
        }
        _ => return Err("unsupported dimensioned operation"),
    }
    a.expression()
}

/// Convert a literal while keeping absolute temperatures distinct from intervals.
pub fn convert(value: f64, from: &str, to: &str, difference: bool) -> Result<f64> {
    Measure::new(value, from, difference)?.convert(to)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compound_units_and_temperatures() {
        for (a, x, b, y) in [
            ("in", 1., "mm", 25.4),
            ("mm4", 1e12, "m4", 1.),
            ("MPa", 1., "N/mm2", 1.),
            ("kgf-cm", 1., "Nm", 0.0980665),
            ("mAh", 2000., "Ah", 2.),
            ("fl oz", 12., "mL", 354.88235475),
            ("rev", 1., "deg", 360.),
            ("degF", 32., "degC", 0.),
        ] {
            assert!((convert(x, a, b, false).unwrap() - y).abs() < 1e-8, "{a}");
        }
        assert!((convert(18., "degF", "K", true).unwrap() - 10.).abs() < 1e-8);
        assert!(convert(5., "W", "V", false).is_err());
    }
}
