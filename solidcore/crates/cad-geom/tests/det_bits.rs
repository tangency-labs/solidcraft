//! det's results, bit for bit, for a spread of arguments (#13866).
//!
//! `cad_geom::det` exists so every platform computes the same bits. This table was produced on
//! `x86_64` Linux, and solidcore's tests run it there. Run on macOS (`aarch64`), Windows or
//! `wasm32-wasip1` (`cargo test -p cad-geom --test det_bits --target ...`), a function that
//! rounds one argument differently on one of them fails here instead of moving a design's
//! geometry on that platform only. A NaN result compares as NaN, not by its bits: wasm does not
//! fix a NaN's payload.
//!
//! To print the table again after a deliberate change of det's implementation:
//! `cargo test -p cad-geom --test det_bits -- --ignored --nocapture print_table`.

use cad_geom::det;

/// The arguments of every one-argument function: zeros of both signs, the smallest subnormal,
/// tiny and small values, the angles where trig reductions turn (pi/4, pi/2, pi), the edge of
/// `exp`'s range, large arguments that need the long trig reduction, and negatives.
const ARGS: [f64; 22] = [
    0.0,
    -0.0,
    5e-324,
    1e-300,
    1e-8,
    0.1,
    0.5,
    std::f64::consts::FRAC_PI_4,
    1.0,
    std::f64::consts::FRAC_PI_2,
    2.0,
    std::f64::consts::PI,
    10.0,
    100.0,
    709.5,
    1e6,
    1e22,
    -0.3,
    -2.5,
    -1e3,
    f64::INFINITY,
    0.999_999_999_999,
];

/// The argument pairs of `atan2`, `powf`, `hypot`, `log` and `powi` (`b` cast to `i32`).
const PAIRS: [(f64, f64); 18] = [
    (1.0, 1.0),
    (-1.0, -1.0),
    (0.0, -1.0),
    (-0.0, -1.0),
    (3.0, 4.0),
    (1e-300, 1e300),
    (2.0, 0.5),
    (2.0, -3.0),
    (-2.0, 3.0),
    (-2.0, 0.5),
    (10.0, 308.0),
    (0.5, 1000.0),
    (1.0001, 100_000.0),
    (1e308, 1e308),
    (std::f64::consts::E, std::f64::consts::PI),
    (1.1, 100.0),
    (-3.0, 7.0),
    (0.7, -9.0),
];

const UNARY: [&str; 26] = [
    "sin",
    "cos",
    "sin_cos.0",
    "sin_cos.1",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "exp",
    "exp2",
    "exp_m1",
    "ln",
    "ln_1p",
    "log2",
    "log10",
    "cbrt",
    "sqrt",
    "powi2",
    "erfc",
    "ln_gamma",
];

const BINARY: [&str; 5] = ["atan2", "powf", "hypot", "log", "powi"];

fn unary(name: &str, x: f64) -> Option<f64> {
    Some(match name {
        "sin" => det::sin(x),
        "cos" => det::cos(x),
        "sin_cos.0" => det::sin_cos(x).0,
        "sin_cos.1" => det::sin_cos(x).1,
        "tan" => det::tan(x),
        "asin" => det::asin(x),
        "acos" => det::acos(x),
        "atan" => det::atan(x),
        "sinh" => det::sinh(x),
        "cosh" => det::cosh(x),
        "tanh" => det::tanh(x),
        "asinh" => det::asinh(x),
        "acosh" => det::acosh(x),
        "atanh" => det::atanh(x),
        "exp" => det::exp(x),
        "exp2" => det::exp2(x),
        "exp_m1" => det::exp_m1(x),
        "ln" => det::ln(x),
        "ln_1p" => det::ln_1p(x),
        "log2" => det::log2(x),
        "log10" => det::log10(x),
        "cbrt" => det::cbrt(x),
        "sqrt" => det::sqrt(x),
        "powi2" => det::powi(x, 2),
        "erfc" => det::erfc(x),
        "ln_gamma" => det::ln_gamma(x),
        _ => return None,
    })
}

#[allow(clippy::cast_possible_truncation)] // the pairs' second values are small integers for powi
fn binary(name: &str, a: f64, b: f64) -> Option<f64> {
    Some(match name {
        "atan2" => det::atan2(a, b),
        "powf" => det::powf(a, b),
        "hypot" => det::hypot(a, b),
        "log" => det::log(a, b),
        "powi" => det::powi(a, b as i32),
        _ => return None,
    })
}

/// `f`'s result against `want`: the same bits, or both NaN.
fn same(got: f64, want: u64) -> bool {
    let w = f64::from_bits(want);
    if w.is_nan() {
        got.is_nan()
    } else {
        got.to_bits() == want
    }
}

#[test]
fn unary_results_are_pinned() {
    let mut bad = Vec::new();
    for (name, want) in UNARY.iter().zip(UNARY_BITS.iter()) {
        for (x, w) in ARGS.iter().zip(want.iter()) {
            let got = unary(name, *x).unwrap_or(f64::NAN);
            if !same(got, *w) {
                bad.push(format!(
                    "{name}({x:e}) = {got:e} ({:#018x}), pinned {:e} ({w:#018x})",
                    got.to_bits(),
                    f64::from_bits(*w)
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "det results differ from the pinned bits:\n{}",
        bad.join("\n")
    );
}

#[test]
fn binary_results_are_pinned() {
    let mut bad = Vec::new();
    for (name, want) in BINARY.iter().zip(BINARY_BITS.iter()) {
        for ((a, b), w) in PAIRS.iter().zip(want.iter()) {
            let got = binary(name, *a, *b).unwrap_or(f64::NAN);
            if !same(got, *w) {
                bad.push(format!(
                    "{name}({a:e}, {b:e}) = {got:e} ({:#018x}), pinned {:e} ({w:#018x})",
                    got.to_bits(),
                    f64::from_bits(*w)
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "det results differ from the pinned bits:\n{}",
        bad.join("\n")
    );
}

/// Prints `UNARY_BITS` and `BINARY_BITS` as they are on this machine.
#[test]
#[ignore = "prints the table; run by hand after a deliberate change of det"]
#[allow(clippy::print_stdout)]
fn print_table() {
    println!(
        "const UNARY_BITS: [[u64; {}]; {}] = [",
        ARGS.len(),
        UNARY.len()
    );
    for name in UNARY {
        println!("    // {name}");
        print!("    [");
        for x in ARGS {
            print!("{:#018x}, ", unary(name, x).unwrap_or(f64::NAN).to_bits());
        }
        println!("],");
    }
    println!("];");
    println!(
        "const BINARY_BITS: [[u64; {}]; {}] = [",
        PAIRS.len(),
        BINARY.len()
    );
    for name in BINARY {
        println!("    // {name}");
        print!("    [");
        for (a, b) in PAIRS {
            print!(
                "{:#018x}, ",
                binary(name, a, b).unwrap_or(f64::NAN).to_bits()
            );
        }
        println!("],");
    }
    println!("];");
}

// The table from `print_table` (x86_64 Linux, libm 0.2.16), four values to a line.
#[rustfmt::skip]
const UNARY_BITS: [[u64; 22]; 26] = [
    // sin
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb98eaecb8bcb2c, 0x3fdeaee8744b05f0, 0x3fe6a09e667f3bcc,
        0x3feaed548f090cee, 0x3ff0000000000000, 0x3fed18f6ead1b446, 0x3ca1a62633145c07,
        0xbfe1689ef5f34f52, 0xbfe03425b78c4db8, 0xbfdeae0a897be735, 0xbfd6664b2568d867,
        0xbfeb453ab76bf397, 0xbfd2e9cd95baba33, 0xbfe326af0dcfcab0, 0xbfea75cc150a206b,
        0xfff8000000000000, 0x3feaed548f08f9ec,
    ],
    // cos
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000000000000, 0x3fefd712f9a817c1, 0x3fec1528065b7d50, 0x3fe6a09e667f3bcd,
        0x3fe14a280fb5068c, 0x3c91a62633145c07, 0xbfdaa22657537205, 0xbff0000000000000,
        0xbfead9ac890c6b1f, 0x3feb981dbf665fdf, 0x3fec1564a33055c3, 0x3fedf9df9906d32c,
        0x3fe0be2cef01c8f4, 0x3fee921dd42f09ba, 0xbfe9a2f7ef858b7d, 0x3fe1ff026793f1bc,
        0xfff8000000000000, 0x3fe14a280fb52427,
    ],
    // sin_cos.0
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb98eaecb8bcb2c, 0x3fdeaee8744b05f0, 0x3fe6a09e667f3bcc,
        0x3feaed548f090cee, 0x3ff0000000000000, 0x3fed18f6ead1b446, 0x3ca1a62633145c07,
        0xbfe1689ef5f34f52, 0xbfe03425b78c4db8, 0xbfdeae0a897be735, 0xbfd6664b2568d867,
        0xbfeb453ab76bf397, 0xbfd2e9cd95baba33, 0xbfe326af0dcfcab0, 0xbfea75cc150a206b,
        0xfff8000000000000, 0x3feaed548f08f9ec,
    ],
    // sin_cos.1
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000000000000, 0x3fefd712f9a817c1, 0x3fec1528065b7d50, 0x3fe6a09e667f3bcd,
        0x3fe14a280fb5068c, 0x3c91a62633145c07, 0xbfdaa22657537205, 0xbff0000000000000,
        0xbfead9ac890c6b1f, 0x3feb981dbf665fdf, 0x3fec1564a33055c3, 0x3fedf9df9906d32c,
        0x3fe0be2cef01c8f4, 0x3fee921dd42f09ba, 0xbfe9a2f7ef858b7d, 0x3fe1ff026793f1bc,
        0xfff8000000000000, 0x3fe14a280fb52427,
    ],
    // tan
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb9af8877430b80, 0x3fe17b4f5bf3474a, 0x3fefffffffffffff,
        0x3ff8eb245cbee3a6, 0x434d02967c31cdb5, 0xc0017af62e0950f8, 0xbca1a62633145c07,
        0x3fe4bf5f34be3782, 0xbfe2ca74d62b5d38, 0xbfe17aab3230e456, 0xbfd7e9768ab734c0,
        0xbffa0f79c1b6b258, 0xbfd3cc2a44e29998, 0x3fe7e79b4e00bb15, 0xbff786729f34311a,
        0xfff8000000000000, 0x3ff8eb245cbea763,
    ],
    // asin
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb9a49276037884, 0x3fe0c152382d7366, 0x3fece8276c3e139c,
        0x3ff921fb54442d18, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xbfd380159e14f6ff, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0x3ff921f9d8a53c2f,
    ],
    // acos
    [
        0x3ff921fb54442d18, 0x3ff921fb54442d18, 0x3ff921fb54442d18, 0x3ff921fb54442d18,
        0x3ff921fb5194fb3c, 0x3ff787b22ce3f590, 0x3ff0c152382d7366, 0x3fe55bcf3c4a4694,
        0x0000000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0x3ffe0200bbc96ad8, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0x3eb7b9ef0e8f28a8,
    ],
    // atan
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb983e282e2cc4d, 0x3fddac670561bb4f, 0x3fe54e04c05d06a0,
        0x3fe921fb54442d18, 0x3ff00fe987ed02ff, 0x3ff1b6e192ebbe44, 0x3ff433b8a322ddd2,
        0x3ff789bd2c160054, 0x3ff8f905eb2def22, 0x3ff91c356bf85098, 0x3ff921fa47d4b30d,
        0x3ff921fb54442d18, 0xbfd2a73a661eaf06, 0xbff30b6d796a4da8, 0xbff91de2c0e658bd,
        0x3ff921fb54442d18, 0x3fe921fb54441b81,
    ],
    // sinh
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb9a487337b59b3, 0x3fe0acd00fe63b97, 0x3febcc270b522736,
        0x3ff2cd9fc44eb982, 0x4002690f661dd820, 0x400d03cf63b6e1a0, 0x402718f45d72e672,
        0x40c5829dced69992, 0x48e3494a9b171bf5, 0x7fd81e9b4b52d0c9, 0x7ff0000000000000,
        0x7ff0000000000000, 0xbfd37d42af54b926, 0xc0183368cdb0b6d3, 0xfff0000000000000,
        0x7ff0000000000000, 0x3ff2cd9fc44e9e5d,
    ],
    // cosh
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000000000000, 0x3ff0147f40224b38, 0x3ff20ac1862ae8d0, 0x3ff531994ce525b9,
        0x3ff8b07551d9f551, 0x400412cc2a8d4e9e, 0x400e18fa0df2d9bc, 0x40272f147fee4000,
        0x40c5829dd053712e, 0x48e3494a9b171bf5, 0x7fd81e9b4b52d0c9, 0x7ff0000000000000,
        0x7ff0000000000000, 0x3ff0b9b4e0b6ec4c, 0x40188776e4b30aa3, 0x7ff0000000000000,
        0x7ff0000000000000, 0x3ff8b07551d9e0a3,
    ],
    // tanh
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb983d7795f413a, 0x3fdd9353d7568af3, 0x3fe4fc441fa6d6d6,
        0x3fe85efab514f394, 0x3fed594fdae482ba, 0x3feed9505e1bc3d4, 0x3fefe175fa292810,
        0x3feffffffdc96f35, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000000000000, 0xbfd2a4dda7d914f9, 0xbfef9258260a71c2, 0xbff0000000000000,
        0x3ff0000000000000, 0x3fe85efab514e4ce,
    ],
    // asinh
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3a, 0x3fb98eb9e7e5fc3f, 0x3fdecc2caec5160a, 0x3fe7144779e3f0bb,
        0x3fec34366179d427, 0x3ff3bc04e847ec05, 0x3ff719218313d087, 0x3ffdcbf69f10006d,
        0x4007fc5c506d2bdb, 0x40153180a93d3c2a, 0x401d07e4a6c96603, 0x402d046ec97fa3cc,
        0x4049accd6e153de6, 0xbfd2ec4ea565fcc1, 0xbffa5b0f0be9dcf6, 0xc01e67530a363e15,
        0x7ff0000000000000, 0x3fec34366179bb46,
    ],
    // acosh
    [
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x0000000000000000, 0x3ff05f23c6cbaf31, 0x3ff5124271980434, 0x3ffcfc02f90106c1,
        0x4007f21ed1ce05d4, 0x401531738dcbc626, 0x401d07e464213b9e, 0x402d046ec97fa2b3,
        0x4049accd6e153de6, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0xfff8000000000000,
    ],
    // atanh
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee2308c3b, 0x3fb9af93cd234412, 0x3fe193ea7aad030a, 0x3ff0f2eb07023069,
        0x7ff0000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xbfd3cf2b50617c96, 0x7ff8000000000000, 0x7ff8000000000000,
        0xfff8000000000000, 0x402c52fe24acee6d,
    ],
    // exp
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000002af31dc, 0x3ff1aec7b35a00d4, 0x3ffa61298e1e069c, 0x40018bd669471caa,
        0x4005bf0a8b14576a, 0x40133dedc855935f, 0x401d8e64b8d4ddae, 0x403724046eb09339,
        0x40d5829dcf950560, 0x48f3494a9b171bf5, 0x7fe81e9b4b52d0c9, 0x7ff0000000000000,
        0x7ff0000000000000, 0x3fe7b4c869c37c05, 0x3fb50385c094f425, 0x0000000000000000,
        0x7ff0000000000000, 0x4005bf0a8b143f80,
    ],
    // exp2
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3ff0000001dc53be, 0x3ff125fbee250664, 0x3ff6a09e667f3bcd, 0x3ffb93bbf8582e13,
        0x4000000000000000, 0x4007c3f73e5e9df5, 0x4010000000000000, 0x4021a6637e666f83,
        0x4090000000000000, 0x4630000000000000, 0x6c46a09e667f3bcd, 0x7ff0000000000000,
        0x7ff0000000000000, 0x3fe9fdf8bcce533e, 0x3fc6a09e667f3bcd, 0x0170000000000000,
        0x7ff0000000000000, 0x3fffffffffffe79d,
    ],
    // exp_m1
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee3fdb764, 0x3fbaec7b35a00d3a, 0x3fe4c2531c3c0d38, 0x3ff317acd28e3955,
        0x3ffb7e151628aed2, 0x400e7bdb90ab26be, 0x40198e64b8d4ddae, 0x403624046eb09339,
        0x40d5825dcf950560, 0x48f3494a9b171bf5, 0x7fe81e9b4b52d0c9, 0x7ff0000000000000,
        0x7ff0000000000000, 0xbfd0966f2c7907f6, 0xbfed5f8f47ed617c, 0xbff0000000000000,
        0x7ff0000000000000, 0x3ffb7e1516287f01,
    ],
    // ln
    [
        0xfff0000000000000, 0xfff0000000000000, 0xc0874385446d71c3, 0xc085963447f87fb5,
        0xc0326bb1bbb55516, 0xc0026bb1bbb55515, 0xbfe62e42fefa39ef, 0xbfceeb95b094c193,
        0x0000000000000000, 0x3fdce6bb25aa1315, 0x3fe62e42fefa39ef, 0x3ff250d048e7a1bd,
        0x40026bb1bbb55516, 0x40126bb1bbb55516, 0x401a421c25960b33, 0x402ba18a998fffa0,
        0x40495414621954fe, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0xbd719780000009ac,
    ],
    // ln_1p
    [
        0x0000000000000000, 0x8000000000000000, 0x0000000000000001, 0x01a56e1fc2f8f359,
        0x3e45798ee0636111, 0x3fb8663f793c46c7, 0x3fd9f323ecbf984c, 0x3fe28c6c3a79fe29,
        0x3fe62e42fefa39ef, 0x3fee3703db0ab11a, 0x3ff193ea7aad030a, 0x3ff6bcbed09f00af,
        0x40032ee3b77f374c, 0x401275e2271bba31, 0x401a438d5d20e4fd, 0x402ba18abb1dedc8,
        0x40495414621954fe, 0xbfd6d3c324e13f4e, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0x3fe62e42fefa2858,
    ],
    // log2
    [
        0xfff0000000000000, 0xfff0000000000000, 0xc090c80000000000, 0xc08f24a09f1a8b89,
        0xc03a934f0979a371, 0xc00a934f0979a371, 0xbff0000000000000, 0xbfd64de32d9c8824,
        0x0000000000000000, 0x3fe4d90e6931bbee, 0x3ff0000000000000, 0x3ffa6c873498ddf7,
        0x400a934f0979a371, 0x401a934f0979a371, 0x4022f0fa332f5313, 0x4033ee7b471b3a95,
        0x405245465683a05e, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0xbd79612d57843d22,
    ],
    // log10
    [
        0xfff0000000000000, 0xfff0000000000000, 0xc07434e6420f4374, 0xc072c00000000000,
        0xc020000000000000, 0xbff0000000000000, 0xbfd34413509f79ff, 0xbfbadb63b88d410d,
        0x0000000000000000, 0x3fc91a74c4f85377, 0x3fd34413509f79ff, 0x3fdfd14db31ba3bb,
        0x3ff0000000000000, 0x4000000000000000, 0x4006cec021bc86b2, 0x4018000000000000,
        0x4036000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0xbd5e8f617be9ac75,
    ],
    // cbrt
    [
        0x0000000000000000, 0x8000000000000000, 0x2990000000000000, 0x2b2bff2ee48e0530,
        0x3f61a62d511f2b53, 0x3fddb4c7760bcff3, 0x3fe965fea53d6e3d, 0x3fed8639fdcb60ea,
        0x3ff0000000000000, 0x3ff2996264e0e3fe, 0x3ff428a2f98d728b, 0x3ff76ef7e73104b7,
        0x40013c484138704f, 0x401290fca9c761f8, 0x4021d68aacae304a, 0x4059000000000000,
        0x41748bd9ae67b4ba, 0xbfe56bfea66ef78d, 0xbff5b7209557b0ee, 0xc024000000000000,
        0x7ff0000000000000, 0x3feffffffffff446,
    ],
    // sqrt
    [
        0x0000000000000000, 0x8000000000000000, 0x1e60000000000000, 0x20ca2fe76a3f9475,
        0x3f1a36e2eb1c432d, 0x3fd43d136248490f, 0x3fe6a09e667f3bcd, 0x3fec5bf891b4ef6a,
        0x3ff0000000000000, 0x3ff40d931ff62705, 0x3ff6a09e667f3bcd, 0x3ffc5bf891b4ef6a,
        0x40094c583ada5b53, 0x4024000000000000, 0x403aa2edcf8bddbc, 0x408f400000000000,
        0x42374876e8000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x7ff0000000000000, 0x3fefffffffffee68,
    ],
    // powi2
    [
        0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
        0x3c9cd2b297d889bd, 0x3f847ae147ae147c, 0x3fd0000000000000, 0x3fe3bd3cc9be45de,
        0x3ff0000000000000, 0x4003bd3cc9be45de, 0x4010000000000000, 0x4023bd3cc9be45de,
        0x4059000000000000, 0x40c3880000000000, 0x411eb97900000000, 0x426d1a94a2000000,
        0x4911efc659cf7d4c, 0x3fb70a3d70a3d70a, 0x4019000000000000, 0x412e848000000000,
        0x7ff0000000000000, 0x3fefffffffffb9a2,
    ],
    // erfc
    [
        0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000, 0x3ff0000000000000,
        0x3feffffff9f12ae0, 0x3fec66b42bb6099a, 0x3fdeb02147ce245c, 0x3fd1116cf45a523c,
        0x3fc4226162fbddd5, 0x3f9af3e96ff0126b, 0x3f7328f5ec350e67, 0x3ee29d58448397f0,
        0x36a7d8a7f2a8a2d0, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
        0x0000000000000000, 0x3ff5420e22077a84, 0x3ffffe5547a64df5, 0x4000000000000000,
        0x0000000000000000, 0x3fc4226162fc1840,
    ],
    // ln_gamma
    [
        0x7ff0000000000000, 0x7ff0000000000000, 0x40874385446d71c3, 0x4085963447f87fb5,
        0x40326bb1bb9c8a88, 0x4002058e35f3deed, 0x3fe250d048e7a1bd, 0x3fc54c87f5de5789,
        0x0000000000000000, 0xbfbdabdf1a1d104e, 0x0000000000000000, 0x3fea7c795ea35deb,
        0x40299a8921a7f7d0, 0x40767225b4879463, 0x40aed362888de387, 0x416871921236750d,
        0x44da49c2d568d5d1, 0x3ff76ffc1f04debc, 0xbfaccbf9f5ed0f20, 0x7ff0000000000000,
        0x7ff0000000000000, 0x3d644efb432d1310,
    ],
];
#[rustfmt::skip]
const BINARY_BITS: [[u64; 18]; 5] = [
    // atan2
    [
        0x3fe921fb54442d18, 0xc002d97c7f3321d2, 0x400921fb54442d18, 0xc00921fb54442d18,
        0x3fe4978fa3269ee1, 0x0000000000000000, 0x3ff5368c951e9cfd, 0x40046dc09ec29433,
        0xbfe2d0ead6066395, 0xbff5368c951e9cfd, 0x3fa09e170c5ddc6f, 0x3f40624dbc099a55,
        0x3ee4f93ef93fa94f, 0x3fe921fb54442d18, 0x3fe6d33a19bdb315, 0x3f8686ef76e2510c,
        0xbfd9e9bf3d20dc71, 0x400883034db83ada,
    ],
    // powf
    [
        0x3ff0000000000000, 0xbff0000000000000, 0x7ff0000000000000, 0xfff0000000000000,
        0x4054400000000000, 0x0000000000000000, 0x3ff6a09e667f3bcd, 0x3fc0000000000000,
        0xc020000000000000, 0xfff8000000000000, 0x7fe1ccf385ebc8a0, 0x0170000000000000,
        0x40d57fdd2fe62a3d, 0x7ff0000000000000, 0x403724046eb09338, 0x40caea4e6126bb95,
        0xc0a1160000000000, 0x4038c7eb2c93fcc8,
    ],
    // hypot
    [
        0x3ff6a09e667f3bcd, 0x3ff6a09e667f3bcd, 0x3ff0000000000000, 0x3ff0000000000000,
        0x4014000000000000, 0x7e37e43c8800759c, 0x40007e0f66afed07, 0x400cd82b446159f3,
        0x400cd82b446159f3, 0x40007e0f66afed07, 0x40734298c28a5811, 0x408f400041893707,
        0x40f86a0000053e72, 0x7fe92c80954c51f5, 0x40109e0f1497b79c, 0x405900631ec589f6,
        0x401e768d399dc470, 0x40220deab0f36e03,
    ],
    // log
    [
        0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000, 0xfff8000000000000,
        0x3fe95c01a39fbd68, 0xbff0000000000000, 0xbff0000000000000, 0xfff8000000000000,
        0xfff8000000000000, 0xfff8000000000000, 0x3fd9b7c06f23da99, 0xbfb9b019c0d4a2a9,
        0x3ee236f7e59690ac, 0x3ff0000000000000, 0x3febf445fbb19fb3, 0x3f95316c0a18add6,
        0xfff8000000000000, 0xfff8000000000000,
    ],
    // powi
    [
        0x3ff0000000000000, 0xbff0000000000000, 0x7ff0000000000000, 0xfff0000000000000,
        0x4054400000000000, 0x0000000000000000, 0x3ff0000000000000, 0x3fc0000000000000,
        0xc020000000000000, 0x3ff0000000000000, 0x7fe1ccf385ebc8a3, 0x0170000000000000,
        0x40d57fdd2fe5f8bd, 0x7ff0000000000000, 0x403415e5bf6fb105, 0x40caea4e6126bb8c,
        0xc0a1160000000000, 0x4038c7eb2c93fcc8,
    ],
];

/// `sin_cos` is `sin` and `cos` with one argument reduction, bit for bit: callers that need both
/// call it instead of the two (hidden lines evaluate arcs and turned surfaces this way), and must
/// get the same points. Every argument the table checks, and a dense sweep over the angles a
/// curve or surface parameter takes, with the far reductions too.
#[test]
fn sin_cos_is_sin_and_cos() {
    let mut args: Vec<f64> = ARGS.to_vec();
    for k in 0..200_000_i32 {
        let x = f64::from(k - 100_000) * 1.000_123_456_7e-4;
        args.extend([x, x * 1e3, x * 1e9, std::f64::consts::FRAC_PI_4 * x]);
    }
    for x in args {
        let (s, c) = det::sin_cos(x);
        for (got, want, what) in [(s, det::sin(x), "sin"), (c, det::cos(x), "cos")] {
            assert!(
                got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan()),
                "{what} of {x:e}: sin_cos gives {got:e}, {what} {want:e}"
            );
        }
    }
}
