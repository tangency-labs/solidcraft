//! The maths a script sees (docs/design/scripting.md, section 2, "Deterministic maths"). The
//! transcendental functions and float `**` come from the host ([`Maths`]), so they give the same
//! bits on every machine; this crate depends on no maths library. Rhai's own maths package (the
//! platform's libm) is never loaded, and fast operators are off so `**` can't reach its built-in
//! `powf`. Everything else here is exact IEEE arithmetic (`sqrt`, `floor`, `abs`, ...).

use rhai::{Array, Dynamic, Engine, EvalAltResult, FLOAT, INT, Position};

/// The transcendental functions, from the host (SolidCraft passes solidcore's `math::det`).
#[derive(Clone, Copy, Debug)]
pub struct Maths {
    pub sin: fn(f64) -> f64,
    pub cos: fn(f64) -> f64,
    pub tan: fn(f64) -> f64,
    pub asin: fn(f64) -> f64,
    pub acos: fn(f64) -> f64,
    pub atan: fn(f64) -> f64,
    pub atan2: fn(f64, f64) -> f64,
    pub sinh: fn(f64) -> f64,
    pub cosh: fn(f64) -> f64,
    pub tanh: fn(f64) -> f64,
    pub asinh: fn(f64) -> f64,
    pub acosh: fn(f64) -> f64,
    pub atanh: fn(f64) -> f64,
    pub exp: fn(f64) -> f64,
    pub ln: fn(f64) -> f64,
    pub log10: fn(f64) -> f64,
    pub log: fn(f64, f64) -> f64,
    pub powf: fn(f64, f64) -> f64,
    pub powi: fn(f64, i32) -> f64,
    pub cbrt: fn(f64) -> f64,
    pub hypot: fn(f64, f64) -> f64,
}

type Res<T> = Result<T, Box<EvalAltResult>>;

fn fail(message: String) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorArithmetic(message, Position::NONE))
}

/// The text of one number for Rust to parse: trimmed, with a pasted minus sign, or a dash in its
/// place, as `-`. The characters are those `solidcraft-display-units` reads as a minus; this crate
/// uses no SolidCraft crate. A dash between two numbers is still no number.
fn number_text(s: &str) -> String {
    s.trim().replace(['\u{2212}', '\u{FE63}', '\u{FF0D}', '\u{2013}', '\u{2010}', '\u{2011}'], "-")
}

fn to_int(x: FLOAT, what: &str) -> Res<INT> {
    if !x.is_finite() || x < INT::MIN as FLOAT || x >= INT::MAX as FLOAT {
        return Err(fail(format!("{what}: {x} has no whole-number value")));
    }
    Ok(x as INT)
}

/// Register a function of one number for both integers and floats.
macro_rules! unary {
    ($engine:expr, $name:literal, $f:expr) => {{
        let f: fn(f64) -> f64 = $f;
        $engine.register_fn($name, move |x: FLOAT| f(x));
        $engine.register_fn($name, move |x: INT| f(x as FLOAT));
    }};
}

/// Register a function of two numbers for every mix of integers and floats.
macro_rules! binary {
    ($engine:expr, $name:literal, $f:expr) => {{
        let f: fn(f64, f64) -> f64 = $f;
        $engine.register_fn($name, move |x: FLOAT, y: FLOAT| f(x, y));
        $engine.register_fn($name, move |x: FLOAT, y: INT| f(x, y as FLOAT));
        $engine.register_fn($name, move |x: INT, y: FLOAT| f(x as FLOAT, y));
        $engine.register_fn($name, move |x: INT, y: INT| f(x as FLOAT, y as FLOAT));
    }};
}

/// The host's transcendental functions and `**` on floats. Integer `**` stays Rhai's exact,
/// overflow-checked one.
pub(crate) fn register_det(engine: &mut Engine, m: Maths) {
    unary!(engine, "sin", m.sin);
    unary!(engine, "cos", m.cos);
    unary!(engine, "tan", m.tan);
    unary!(engine, "asin", m.asin);
    unary!(engine, "acos", m.acos);
    unary!(engine, "atan", m.atan);
    binary!(engine, "atan", m.atan2);
    binary!(engine, "atan2", m.atan2);
    unary!(engine, "sinh", m.sinh);
    unary!(engine, "cosh", m.cosh);
    unary!(engine, "tanh", m.tanh);
    unary!(engine, "asinh", m.asinh);
    unary!(engine, "acosh", m.acosh);
    unary!(engine, "atanh", m.atanh);
    unary!(engine, "exp", m.exp);
    unary!(engine, "ln", m.ln);
    unary!(engine, "log", m.log10);
    unary!(engine, "log10", m.log10);
    binary!(engine, "log", m.log);
    unary!(engine, "cbrt", m.cbrt);
    binary!(engine, "hypot", m.hypot);

    let (powf, powi) = (m.powf, m.powi);
    let pow_fi = move |x: FLOAT, y: INT| match i32::try_from(y) {
        Ok(n) => powi(x, n),
        Err(_) => powf(x, y as FLOAT),
    };
    for op in ["**", "pow"] {
        engine.register_fn(op, move |x: FLOAT, y: FLOAT| powf(x, y));
        engine.register_fn(op, pow_fi);
        engine.register_fn(op, move |x: INT, y: FLOAT| powf(x as FLOAT, y));
    }
    engine.register_fn("**=", move |x: &mut FLOAT, y: FLOAT| *x = powf(*x, y));
    engine.register_fn("**=", move |x: &mut FLOAT, y: INT| *x = pow_fi(*x, y));
}

/// Without host maths, float `**` throws rather than fall back to Rhai's built-in (libm) `powf`.
pub(crate) fn register_no_float_pow(engine: &mut Engine) {
    let no = || -> Res<FLOAT> { Err(fail("`**` on a non-integer is not available in this script; use integers".into())) };
    for op in ["**", "pow"] {
        engine.register_fn(op, move |_: FLOAT, _: FLOAT| no());
        engine.register_fn(op, move |_: FLOAT, _: INT| no());
        engine.register_fn(op, move |_: INT, _: FLOAT| no());
    }
    engine.register_fn("**=", move |_: &mut FLOAT, _: FLOAT| no().map(|_| ()));
    engine.register_fn("**=", move |_: &mut FLOAT, _: INT| no().map(|_| ()));
}

/// The exact helpers every script has: rounding, `sqrt`, `abs`, `min`, `max`, `sum`, the
/// conversions and the constants.
pub(crate) fn register_exact(engine: &mut Engine) {
    // Unary minus and plus come from Rhai's arithmetic package, which is not loaded.
    engine.register_fn("-", |x: INT| -> Res<INT> { x.checked_neg().ok_or_else(|| fail(format!("Negation overflow: -{x}"))) });
    engine.register_fn("-", |x: FLOAT| -x);
    engine.register_fn("+", |x: INT| x);
    engine.register_fn("+", |x: FLOAT| x);
    engine.register_fn("PI", || std::f64::consts::PI);
    engine.register_fn("E", || std::f64::consts::E);
    unary!(engine, "sqrt", f64::sqrt);
    engine.register_fn("floor", |x: FLOAT| x.floor());
    engine.register_fn("ceiling", |x: FLOAT| x.ceil());
    engine.register_fn("ceil", |x: FLOAT| x.ceil());
    engine.register_fn("round", |x: FLOAT| x.round());
    engine.register_fn("round", |x: FLOAT, places: INT| -> Res<FLOAT> {
        let places = i32::try_from(places)
            .ok()
            .filter(|p| (0..=15).contains(p))
            .ok_or_else(|| fail(format!("round: {places} decimal places; use 0 to 15")))?;
        // Repeated products, the same on every platform (powi calls no libm).
        #[allow(clippy::disallowed_methods)]
        let scale = 10f64.powi(places);
        Ok((x * scale).round() / scale)
    });
    engine.register_fn("int", |x: FLOAT| x.trunc());
    engine.register_fn("fraction", |x: FLOAT| x.fract());
    for name in ["floor", "ceiling", "ceil", "round", "int"] {
        engine.register_fn(name, |x: INT| x);
    }
    engine.register_fn("fraction", |_: INT| 0 as INT);
    // Match Rhai's parsing semantics: trim surrounding whitespace, decimal by default,
    // and an explicit radix from 2 through 36. Rust parsing needs no libm.
    // Registering &str also accepts Rhai strings and method-style calls.
    engine.register_fn("parse_int", |s: &str| -> Res<INT> { number_text(s).parse::<INT>().map_err(|e| fail(format!("parse_int: {e}"))) });
    engine.register_fn("parse_int", |s: &str, radix: INT| -> Res<INT> {
        let base =
            u32::try_from(radix).ok().filter(|r| (2..=36).contains(r)).ok_or_else(|| fail(format!("parse_int: radix {radix}; use 2 to 36")))?;
        INT::from_str_radix(&number_text(s), base).map_err(|e| fail(format!("parse_int: {e}")))
    });
    engine.register_fn("parse_float", |s: &str| -> Res<FLOAT> {
        // Like other float helpers, allow non-finite intermediate values. The JSON
        // boundary rejects them if returned, while is_nan/is_infinite can inspect them.
        number_text(s).parse::<f64>().map_err(|e| fail(format!("parse_float: {e}")))
    });
    engine.register_fn("to_int", |x: FLOAT| to_int(x, "to_int"));
    engine.register_fn("to_int", |x: INT| x);
    engine.register_fn("to_float", |x: INT| x as FLOAT);
    engine.register_fn("to_float", |x: FLOAT| x);
    engine.register_fn("is_nan", |x: FLOAT| x.is_nan());
    engine.register_fn("is_finite", |x: FLOAT| x.is_finite());
    engine.register_fn("is_infinite", |x: FLOAT| x.is_infinite());
    engine.register_fn("abs", |x: FLOAT| x.abs());
    engine.register_fn("abs", |x: INT| -> Res<INT> { x.checked_abs().ok_or_else(|| fail(format!("abs: {x} has no positive integer"))) });
    engine.register_fn("sign", |x: FLOAT| -> INT {
        if x > 0.0 {
            1
        } else if x < 0.0 {
            -1
        } else {
            0
        }
    });
    engine.register_fn("sign", |x: INT| x.signum());
    engine.register_fn("is_zero", |x: FLOAT| x == 0.0);
    engine.register_fn("is_zero", |x: INT| x == 0);
    engine.register_fn("is_odd", |x: INT| x % 2 != 0);
    engine.register_fn("is_even", |x: INT| x % 2 == 0);

    engine.register_fn("min", |x: INT, y: INT| x.min(y));
    engine.register_fn("max", |x: INT, y: INT| x.max(y));
    engine.register_fn("min", |x: FLOAT, y: FLOAT| x.min(y));
    engine.register_fn("max", |x: FLOAT, y: FLOAT| x.max(y));
    engine.register_fn("min", |x: INT, y: FLOAT| (x as FLOAT).min(y));
    engine.register_fn("max", |x: INT, y: FLOAT| (x as FLOAT).max(y));
    engine.register_fn("min", |x: FLOAT, y: INT| x.min(y as FLOAT));
    engine.register_fn("max", |x: FLOAT, y: INT| x.max(y as FLOAT));
    engine.register_fn("min", |a: Array| fold(a, "min", |x, y| Some(x.min(y)), FLOAT::min));
    engine.register_fn("max", |a: Array| fold(a, "max", |x, y| Some(x.max(y)), FLOAT::max));
    engine.register_fn("sum", |a: Array| if a.is_empty() { Ok(Dynamic::from(0 as INT)) } else { fold(a, "sum", INT::checked_add, |x, y| x + y) });
}

/// Fold an array of numbers: integers stay integers, any float makes the result a float.
fn fold(a: Array, name: &str, int: fn(INT, INT) -> Option<INT>, float: fn(FLOAT, FLOAT) -> FLOAT) -> Res<Dynamic> {
    let mut acc: Option<Dynamic> = None;
    for (i, x) in a.iter().enumerate() {
        let next = match (acc.as_ref().map(|d| (d.as_int(), d.as_float())), x.as_int(), x.as_float()) {
            (None, Ok(v), _) => Dynamic::from(v),
            (None, _, Ok(v)) => Dynamic::from(v),
            (Some((Ok(p), _)), Ok(v), _) => Dynamic::from(int(p, v).ok_or_else(|| fail(format!("{name}: the integers overflow; use floats")))?),
            (Some((Ok(p), _)), _, Ok(v)) => Dynamic::from(float(p as FLOAT, v)),
            (Some((_, Ok(p))), Ok(v), _) => Dynamic::from(float(p, v as FLOAT)),
            (Some((_, Ok(p))), _, Ok(v)) => Dynamic::from(float(p, v)),
            _ => return Err(fail(format!("{name}: item {i} is {}, not a number", x.type_name()))),
        };
        acc = Some(next);
    }
    acc.ok_or_else(|| fail(format!("{name}: the array is empty")))
}
