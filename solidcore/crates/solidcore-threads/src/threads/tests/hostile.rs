//! Hostile input to every public function of `crate::threads`, as one permanent sweep: each parameter over a list
//! of hostile values (not a number, infinities, zeros, negative, the smallest and largest floats, whole numbers at
//! the edges of their types, odd and very long text), in combination. Every call runs under `catch_unwind`, so one
//! run reports every panic; every call is timed against [`SLOWEST`]; and every answer that is not an error is
//! checked: no number in it is NaN or infinite, limits of size pass [`Limits::checked_as_thread`] unchanged, basic
//! dimensions are in order ([`types::checked_basic_in_order`]) where the family gives the diameters, and an error
//! says what it is (a thread failure with a message).
//!
//! Each module's sweep records the name of every function it calls; [`public_functions`] reads the module's
//! sources (`src/threads.rs` and every file below `src/threads` but these tests) and lists every `pub fn` there,
//! and each sweep must have called every public function of its files but those [`NOT_SWEPT`] names with the
//! reason. A new public function fails its module's sweep until the sweep calls it.
//!
//! The combinations are thinned to keep the file under about 15 seconds in a debug build: pairs of numbers run
//! over [`numbers`] (34 values), triples over [`few`] (12); the text over [`texts`] and a sample of each family's
//! designations with one character removed or doubled; the whole-catalogue calls over every thread once.

use super::common;

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

use crate::math::det;
use crate::threads::types::{self, Limits};
use crate::threads::Side;
use common::{HOSTILE_F64, HOSTILE_TEXT, HOSTILE_U64};

/// The longest a single call may take, in a debug build with the other tests running beside it. The slowest
/// call measured is a whole-catalogue lookup of a few milliseconds; this leaves a wide margin for a loaded machine.
const SLOWEST: Duration = Duration::from_millis(750);

/// Public functions no sweep calls, by source file and name, each with the reason.
const NOT_SWEPT: [(&str, &str, &str); 12] = [
    (
        "src/threads/num/ratio.rs",
        "Q::get",
        "not reachable: the module `num::ratio` is private and `num` re-exports only `Ratio` and `Tie`",
    ),
    (
        "src/threads/num/ratio.rs",
        "Q::round",
        "not reachable: the module `num::ratio` is private and `num` re-exports only `Ratio` and `Tie`",
    ),
    (
        "src/threads/knuckle.rs",
        "Class::name",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/knuckle.rs",
        "Class::side",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/knuckle.rs",
        "Thread::limits",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/pg.rs",
        "Class::name",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/pg.rs",
        "Class::side",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/pg.rs",
        "Thread::limits",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/square.rs",
        "Class::name",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/square.rs",
        "Class::side",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "src/threads/square.rs",
        "Thread::limits",
        "the family has no classes: its `Class` has no value (`Class::ALL` is empty), so this cannot be called",
    ),
    (
        "*",
        "*_rows",
        "an oracle module's generator of a whole database file: it takes no input, and the family's oracle test calls it and compares every row",
    ),
];

/// Whether a public function is listed in [`NOT_SWEPT`].
fn not_swept(file: &str, key: &str) -> bool {
    let name = key.rsplit("::").next().unwrap_or(key);
    NOT_SWEPT.iter().any(|&(f, k, _)| {
        (f == file && k == key) || (f == "*" && k == "*_rows" && name.ends_with("_rows"))
    })
}

/// Every public function of a source file of the module (a path below the crate's folder, `src/threads/acme.rs`),
/// as `name` for a free function and `Type::name` for a method of an inherent `impl Type`, read from the file up to
/// its unit tests (`mod tests`; the `#[cfg(test)]` of an oracle module above them does not end the reading).
fn public_functions(file: &str) -> Vec<String> {
    let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file))
        .unwrap();
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if line.starts_with("mod tests") {
            break;
        }
        if let Some(rest) = line.strip_prefix("impl") {
            let rest = rest.trim_start_matches(|c: char| c != ' ').trim();
            current = if rest.contains(" for ") {
                None
            } else {
                Some(
                    rest.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or("")
                        .to_string(),
                )
            };
            continue;
        }
        let (method, rest) = if let Some(r) = line.strip_prefix("    pub ") {
            (true, r)
        } else if let Some(r) = line.strip_prefix("pub ") {
            (false, r)
        } else {
            continue;
        };
        let Some(rest) = rest
            .strip_prefix("const fn ")
            .or_else(|| rest.strip_prefix("fn "))
        else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let prefix = module_prefix(file);
        match (&current, method) {
            (Some(t), true) => out.push(format!("{prefix}{t}::{name}")),
            (_, false) => out.push(format!("{prefix}{name}")),
            (None, true) => panic!("{file}: method {name} outside an inherent impl"),
        }
    }
    out
}

/// How a sweep names the functions of a file: `oracle::designation` for a submodule's `designation`,
/// `crate::threads::oracle::catalogue_row` for the module's own `oracle` module, nothing before the name in a
/// family's main file and in `num::ratio`, whose types `num` re-exports.
fn module_prefix(file: &str) -> String {
    let parts: Vec<&str> = file.trim_end_matches(".rs").split('/').collect();
    match parts.as_slice() {
        ["src", "threads", "oracle"] => "crate::threads::oracle::".to_string(),
        ["src", "threads", family, sub] if (*family, *sub) != ("num", "ratio") => {
            format!("{sub}::")
        }
        _ => String::new(),
    }
}

/// Every source file of the module: `src/threads.rs` and every file below `src/threads` but these tests
/// (`src/threads/tests.rs` and the folder `src/threads/tests`), as paths below the crate's folder.
fn source_files() -> Vec<String> {
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = crate_dir.join("src").join("threads");
    let tests = [root.join("tests"), root.join("tests.rs")];
    let mut out = vec!["src/threads.rs".to_string()];
    let mut dirs = vec![root];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if tests.contains(&p) {
                continue;
            }
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let rel = p.strip_prefix(crate_dir).unwrap();
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// The files each sweep covers.
const SWEEPS: [(&str, &[&str]); 18] = [
    (
        "acme",
        &["src/threads/acme.rs", "src/threads/acme/oracle.rs"],
    ),
    (
        "buttress",
        &["src/threads/buttress.rs", "src/threads/buttress/oracle.rs"],
    ),
    ("camera_filter", &["src/threads/camera_filter.rs"]),
    (
        "catalogue",
        &[
            "src/threads/catalogue.rs",
            "src/threads/catalogue/oracle.rs",
            "src/threads/oracle.rs",
        ],
    ),
    ("custom", &["src/threads/custom.rs"]),
    (
        "hose",
        &["src/threads/hose.rs", "src/threads/hose/oracle.rs"],
    ),
    (
        "knuckle",
        &["src/threads/knuckle.rs", "src/threads/knuckle/oracle.rs"],
    ),
    (
        "metric",
        &[
            "src/threads/metric.rs",
            "src/threads/metric/iso965.rs",
            "src/threads/metric/oracle.rs",
        ],
    ),
    (
        "num",
        &[
            "src/threads/num.rs",
            "src/threads/num/ratio.rs",
            "src/threads/types.rs",
        ],
    ),
    ("pg", &["src/threads/pg.rs", "src/threads/pg/oracle.rs"]),
    (
        "pipe",
        &[
            "src/threads/pipe.rs",
            "src/threads/pipe/american.rs",
            "src/threads/pipe/iso.rs",
            "src/threads/pipe/oracle.rs",
        ],
    ),
    (
        "square",
        &["src/threads/square.rs", "src/threads/square/oracle.rs"],
    ),
    ("sti", &["src/threads/sti.rs", "src/threads/sti/oracle.rs"]),
    (
        "tap_drills",
        &[
            "src/threads/tap_drills.rs",
            "src/threads/tap_drills/oracle.rs",
        ],
    ),
    (
        "trapezoidal",
        &[
            "src/threads/trapezoidal.rs",
            "src/threads/trapezoidal/oracle.rs",
        ],
    ),
    (
        "unified",
        &["src/threads/unified.rs", "src/threads/unified/oracle.rs"],
    ),
    ("unj", &["src/threads/unj.rs", "src/threads/unj/oracle.rs"]),
    (
        "whitworth",
        &[
            "src/threads/whitworth.rs",
            "src/threads/whitworth/oracle.rs",
        ],
    ),
];

/// Every source file is in one sweep (`src/threads.rs` has no function), and the module's public functions number
/// what they number now: a change of the count is a change of the API that the sweeps above must follow.
#[test]
fn every_source_file_is_swept() {
    let mut swept: Vec<String> = SWEEPS
        .iter()
        .flat_map(|(_, f)| f.iter().map(|s| (*s).to_string()))
        .collect();
    swept.push("src/threads.rs".to_string());
    swept.sort();
    assert_eq!(swept, source_files());
    assert!(public_functions("src/threads.rs").is_empty());
    let per_file: Vec<(String, usize)> = source_files()
        .into_iter()
        .map(|f| {
            let n = public_functions(&f).len();
            (f, n)
        })
        .collect();
    let total: usize = per_file.iter().map(|(_, n)| n).sum();
    assert_eq!(total, PUBLIC_FUNCTIONS, "{per_file:?}");
}

/// How many public functions the module has (methods and free functions, the test-only oracle modules included).
const PUBLIC_FUNCTIONS: usize = 780;

/// One module's sweep: what it called and what went wrong.
struct Sweep {
    module: &'static str,
    calls: usize,
    answers: usize,
    slowest: (Duration, String),
    called: BTreeSet<String>,
    problems: Vec<String>,
}

/// What an answer holds besides an error: its text, for the check that no number in it is NaN or infinite.
trait Answer {
    /// The text of the answer, `None` for an error or nothing; an error that is no thread failure, or a thread
    /// failure with an empty message, is a problem.
    fn answer(&self) -> Result<Option<String>, String>;
}

impl<T: Debug> Answer for crate::Result<T> {
    fn answer(&self) -> Result<Option<String>, String> {
        match self {
            Ok(v) => Ok(Some(format!("{v:?}"))),
            Err(e) => match e.thread_failure() {
                Some(f) if !f.to_string().is_empty() => Ok(None),
                Some(_) => Err(format!("an error with no message: {e:?}")),
                None => Err(format!("an error that is no thread failure: {e:?}")),
            },
        }
    }
}

impl<T: Debug> Answer for Option<T> {
    fn answer(&self) -> Result<Option<String>, String> {
        Ok(self.as_ref().map(|v| format!("{v:?}")))
    }
}

impl<T: Debug> Answer for Result<T, crate::threads::catalogue::Misread> {
    /// A designation read as written: a refusal of `read` is checked as a thread failure is; what the text writes
    /// that its standard does not is a refusal that says what it is.
    fn answer(&self) -> Result<Option<String>, String> {
        use crate::threads::catalogue::Misread;
        match self {
            Ok(v) => Ok(Some(format!("{v:?}"))),
            Err(Misread::Refused(e)) => match e.thread_failure() {
                Some(f) if !f.to_string().is_empty() => Ok(None),
                Some(_) => Err(format!("an error with no message: {e:?}")),
                None => Err(format!("an error that is no thread failure: {e:?}")),
            },
            Err(_) => Ok(None),
        }
    }
}

/// An answer that holds its input, not checked for being finite.
struct Echo<T>(T);

impl<T> Answer for Echo<T> {
    fn answer(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// A plain answer, always given.
struct Plain<T>(T);

impl<T: Debug> Answer for Plain<T> {
    fn answer(&self) -> Result<Option<String>, String> {
        Ok(Some(format!("{:?}", self.0)))
    }
}

fn not_finite(text: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|t| t == "NaN" || t == "inf")
}

fn short(x: &dyn Debug) -> String {
    format!("{x:?}").chars().take(120).collect()
}

impl Sweep {
    fn new(module: &'static str) -> Sweep {
        Sweep {
            module,
            calls: 0,
            answers: 0,
            slowest: (Duration::ZERO, String::new()),
            called: BTreeSet::new(),
            problems: Vec::new(),
        }
    }

    fn problem(&mut self, p: String) {
        if self.problems.len() < 200 {
            self.problems.push(p);
        }
    }

    /// Calls `f` under `catch_unwind`, timed, and checks its answer. `None` when it panicked.
    fn call<R: Answer>(&mut self, key: &str, ctx: &dyn Debug, f: impl FnOnce() -> R) -> Option<R> {
        self.calls += 1;
        self.called.insert(key.to_string());
        let start = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(f));
        let took = start.elapsed();
        if took > self.slowest.0 {
            self.slowest = (took, format!("{key} {}", short(ctx)));
        }
        if took > SLOWEST {
            self.problem(format!(
                "SLOW {key} {}: {} ms",
                short(ctx),
                took.as_millis()
            ));
        }
        match r {
            Err(p) => {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()));
                self.problem(format!(
                    "PANIC {key} {}: {}",
                    short(ctx),
                    msg.unwrap_or_default()
                ));
                None
            }
            Ok(r) => {
                match r.answer() {
                    Err(why) => self.problem(format!("ERROR {key} {}: {why}", short(ctx))),
                    Ok(Some(text)) => {
                        self.answers += 1;
                        if not_finite(&text) {
                            self.problem(format!(
                                "NOT FINITE {key} {}: {}",
                                short(ctx),
                                short(&text)
                            ));
                        }
                    }
                    Ok(None) => {}
                }
                Some(r)
            }
        }
    }

    /// A plain value (a name, a flag, a number).
    fn val<T: Debug>(&mut self, key: &str, ctx: &dyn Debug, f: impl FnOnce() -> T) -> Option<T> {
        self.call(key, ctx, || Plain(f())).map(|p| p.0)
    }

    /// A function that only holds what it is given (a csv cell or row of the oracle): no panic and no slow call,
    /// but its answer may hold the hostile number or text it was given.
    fn echo<T>(&mut self, key: &str, ctx: &dyn Debug, f: impl FnOnce() -> T) -> Option<T> {
        self.call(key, ctx, || Echo(f())).map(|e| e.0)
    }

    /// Limits of size: they pass the shared rule unchanged.
    fn limits(&mut self, key: &str, ctx: &dyn Debug, l: &Limits) {
        if l.checked_as_thread() != Ok(*l) {
            self.problem(format!("NOT A THREAD {key} {}: {l:?}", short(ctx)));
        }
    }

    /// Basic diameters in order.
    fn basic(
        &mut self,
        key: &str,
        ctx: &dyn Debug,
        minors: [f64; 2],
        pitch: f64,
        major: f64,
        internal: Option<f64>,
    ) {
        if let Err(e) = types::checked_basic_in_order(minors, pitch, major, internal) {
            self.problem(format!(
                "BASIC {key} {}: {e} ({minors:?}, {pitch}, {major}, {internal:?})",
                short(ctx)
            ));
        }
    }

    /// A number that must be finite and above zero.
    fn positive(&mut self, key: &str, ctx: &dyn Debug, x: f64) {
        if !(x.is_finite() && x > 0.0) {
            self.problem(format!("NOT POSITIVE {key} {}: {x}", short(ctx)));
        }
    }

    /// The end of a sweep: no problem, and every public function of its files called.
    fn finish(self) {
        let files = SWEEPS
            .iter()
            .find(|(m, _)| *m == self.module)
            .map(|(_, f)| *f)
            .unwrap();
        let mut missing = Vec::new();
        for file in files {
            for key in public_functions(file) {
                if !not_swept(file, &key) && !self.called.contains(&key) {
                    missing.push(format!("{file}: {key}"));
                }
            }
        }
        let wanted: BTreeSet<String> = files.iter().flat_map(|f| public_functions(f)).collect();
        let unknown: Vec<&String> = self
            .called
            .iter()
            .filter(|k| !wanted.contains(*k))
            .collect();
        println!(
            "{}: {} calls, {} answers, slowest {} ms ({})",
            self.module,
            self.calls,
            self.answers,
            self.slowest.0.as_millis(),
            self.slowest.1
        );
        assert!(
            self.problems.is_empty() && missing.is_empty() && unknown.is_empty(),
            "{}: {} problems:\n{}\nnot called: {missing:?}\ncalled under a name no source has: {unknown:?}",
            self.module,
            self.problems.len(),
            self.problems.join("\n")
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The hostile values
// ---------------------------------------------------------------------------------------------------------------

/// The hostile numbers of `common` and ordinary sizes and pitches beside them.
fn numbers() -> Vec<f64> {
    let mut v = HOSTILE_F64.to_vec();
    v.extend([
        0.25,
        1.25,
        1.5,
        4.0,
        6.0,
        8.0,
        20.0,
        64.0,
        100_000.0,
        det::powi(2.0f64, 53),
    ]);
    v
}

/// Fewer numbers, for the functions of three numbers.
fn few() -> Vec<f64> {
    vec![
        f64::NAN,
        f64::INFINITY,
        -1.0,
        0.0,
        5e-324,
        1e-9,
        0.05,
        0.5,
        1.0,
        13.0,
        1000.0001,
        f64::MAX,
    ]
}

/// The hostile whole numbers of `common` that fit a `u32`, and a few more.
fn whole() -> Vec<u32> {
    let mut v: Vec<u32> = HOSTILE_U64
        .iter()
        .filter_map(|&n| u32::try_from(n).ok())
        .collect();
    v.extend([
        3,
        4,
        5,
        8,
        16,
        20,
        28,
        40,
        48,
        64,
        70,
        105,
        2500,
        4375,
        10_000,
        1 << 31,
    ]);
    v
}

fn small(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

fn tiny(v: u32) -> u8 {
    u8::try_from(v).unwrap_or(u8::MAX)
}

/// Hostile text: that of `common`, very long text, and each of `examples` with one character removed or
/// doubled, its case changed and spaces around it.
fn texts(examples: &[String]) -> Vec<String> {
    let mut v: Vec<String> = HOSTILE_TEXT.iter().map(|s| (*s).to_string()).collect();
    v.extend(
        [
            "1/0",
            "0/0",
            "1e400",
            ".",
            ".5",
            "+5",
            "\u{bd}",
            "\u{202e}1/2",
            "\u{0661}",
            "-inf",
            "1x2x3",
            "0x10",
            "18446744073709551616",
            "340282366920938463463374607431768211456",
            "1,5",
        ]
        .map(str::to_string),
    );
    v.push("9".repeat(5000));
    v.push(" ".repeat(10_000));
    v.push("1/".repeat(5000));
    v.push(format!("1.{}", "0".repeat(5000)));
    v.push("9".repeat(500) + "/16");
    for s in examples {
        v.push(s.clone());
        let cs: Vec<char> = s.chars().collect();
        for i in (0..cs.len()).step_by(2) {
            let mut a = cs.clone();
            a.remove(i);
            v.push(a.iter().collect());
            let mut b = cs.clone();
            b.insert(i, cs[i]);
            v.push(b.iter().collect());
        }
        v.push(s.to_lowercase());
        v.push(s.to_uppercase());
        v.push(format!(" {s} "));
        v.push(format!("{s}{s}"));
        v.push(format!("{s}\u{0}"));
    }
    v.sort();
    v.dedup();
    v
}

/// Every `step`-th of a list of designations, at most `n` of them.
fn sample<T>(all: &[T], n: usize, name: impl Fn(&T) -> String) -> Vec<String> {
    let step = (all.len() / n.max(1)).max(1);
    all.iter().step_by(step).take(n).map(name).collect()
}

fn label(t: &str) -> String {
    t.chars().take(30).collect()
}

const SIDES: [Side; 2] = [Side::External, Side::Internal];

// ---------------------------------------------------------------------------------------------------------------
// The shared modules
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn num_and_types() {
    use crate::threads::num::{self, Decimal, R40Tie, Ratio, Rounding, Tie};
    use crate::threads::types::{Basis, RestsOn};
    use crate::threads::Provenance;
    let mut s = Sweep::new("num");
    let places = [0u32, 1, 2, 4, 5, 10, 12, 22, 23, 28, 36, 37, 255, u32::MAX];
    for &x in &numbers() {
        for &p in &places {
            s.call("py_round", &(x, p), || num::py_round(x, p));
            s.call("half_up", &(x, p), || num::half_up(x, p));
            s.call("half_even", &(x, p), || num::half_even(x, p));
            s.call("half_up_repr", &(x, p), || num::half_up_repr(x, p));
            s.call("Decimal::exact", &(x, p), || Decimal::exact(x, p));
        }
        s.call("py_round_int", &x, || num::py_round_int(x));
        s.call("r4", &x, || num::r4(x));
        s.call("as_printed", &x, || num::as_printed(x));
        s.call("decimal_exponent", &x, || num::decimal_exponent(x));
        s.call("two_figures", &x, || num::two_figures(x));
        s.call("mm_as_written", &x, || num::mm_as_written(x));
        s.call("format_g", &x, || num::format_g(x));
        s.call("hundredths", &x, || num::hundredths(x));
        s.call("fraction_name", &x, || num::fraction_name(x));
        s.call("Decimal::from_f64_repr", &x, || Decimal::from_f64_repr(x));
        s.call("Ratio::from_f64_repr", &x, || Ratio::from_f64_repr(x));
        for tie in [R40Tie::Larger, R40Tie::Smaller] {
            s.call("r40_step", &(x, tie), || num::r40_step(x, tie));
        }
        s.call("checked_positive", &x, || types::checked_positive("x", x));
        for &a in &few() {
            s.call("checked_in_range", &(x, a), || {
                types::checked_in_range("x", x, a, 10.0)
            });
            s.call("checked_in_range", &(x, a), || {
                types::checked_in_range("x", x, 0.0, a)
            });
            s.call("checked_basic_in_order", &(x, a), || {
                types::checked_basic_in_order([x, a], 1.0, 2.0, Some(a))
            });
            s.call("checked_basic_in_order", &(x, a), || {
                types::checked_basic_in_order([0.5, 0.5], x, a, None)
            });
        }
        let l = Limits {
            major_max: Some(x),
            major_min: Some(1.0),
            pitch_max: Some(x),
            pitch_min: None,
            minor_max: Some(0.5),
            minor_min: Some(x),
        };
        s.val("Limits::named", &x, || {
            l.named().iter().filter(|(_, v)| v.is_some()).count()
        });
        if let Some(Ok(c)) = s.call("Limits::checked_as_thread", &x, || l.checked_as_thread()) {
            s.limits("Limits::checked_as_thread", &x, &c);
        }
        if let Some(Ok(mm)) = s.call("Limits::to_mm_as_written", &x, || l.to_mm_as_written()) {
            s.val("Limits::named", &x, || mm.named());
        }
    }
    for step in [
        i32::MIN,
        -1000,
        -81,
        -80,
        -1,
        0,
        1,
        39,
        40,
        41,
        400,
        1000,
        i32::MAX,
    ] {
        s.call("r40_value", &step, || num::r40_value(step));
        s.call("r40_printed", &step, || num::r40_printed(step));
    }
    for &u in &whole() {
        for sep in ["", " ", "-", "\u{0}"] {
            s.call("inch_fraction_label", &(u, sep), || {
                num::inch_fraction_label(u, sep)
            });
        }
        for p in [0u32, 3, 4, u32::MAX] {
            s.val("inch_decimal_label", &(u, p), || {
                num::inch_decimal_label(u, p)
            });
        }
    }
    let examples: Vec<String> = [
        "0.0016",
        "-12",
        "123456789012345678901234567890.1",
        "1 1/4",
        "3/8",
        "1-1/8",
        "0.640327",
    ]
    .map(str::to_string)
    .to_vec();
    for t in texts(&examples) {
        let l = label(&t);
        s.call("Decimal::parse", &l, || Decimal::parse(&t));
        s.call("Ratio::parse", &l, || Ratio::parse(&t));
        s.call("Provenance::from_csv", &l, || Provenance::from_csv(&t));
        for scale in [0u32, 1, 4, 16, 10_000, u32::MAX] {
            s.call("parse_fraction", &(&l, scale), || {
                num::parse_fraction(&t, scale)
            });
        }
    }
    let big = [
        i128::MIN,
        i128::MIN + 1,
        -1,
        0,
        1,
        7,
        i128::from(i64::MAX),
        10i128.pow(28),
        i128::MAX,
    ];
    let mut decimals = Vec::new();
    for &c in &big {
        for sc in [0u32, 1, 4, 28, 36, 37, u32::MAX] {
            if let Some(Some(d)) = s.call("Decimal::new", &(c, sc), || Decimal::new(c, sc)) {
                decimals.push(d);
            }
        }
    }
    let modes = [
        Rounding::HalfEven,
        Rounding::HalfUp,
        Rounding::Ceiling,
        Rounding::Floor,
        Rounding::Down,
        Rounding::Up,
    ];
    for d in &decimals {
        s.val("Decimal::is_sign_negative", d, || d.is_sign_negative());
        s.val("Decimal::coefficient", d, || d.coefficient());
        s.val("Decimal::scale", d, || d.scale());
        s.call("Decimal::to_f64", d, || d.to_f64());
        for &p in &places {
            for m in modes {
                s.call("Decimal::quantize", &(d, p, m), || d.quantize(p, m));
            }
        }
        for e in &decimals {
            s.call("Decimal::checked_add", &(d, e), || d.checked_add(*e));
            s.call("Decimal::checked_sub", &(d, e), || d.checked_sub(*e));
            s.call("Decimal::checked_mul", &(d, e), || d.checked_mul(*e));
            for p in [0u32, 4, 36, u32::MAX] {
                s.call("Decimal::quotient_half_even", &(d, e, p), || {
                    d.quotient_half_even(*e, p)
                });
            }
        }
    }
    let mut ratios = Vec::new();
    for &n in &big {
        for &d in &big {
            if let Some(Some(r)) = s.call("Ratio::new", &(n, d), || Ratio::new(n, d)) {
                ratios.push(r);
            }
        }
    }
    for n in [i64::MIN, -1, 0, 1, i64::MAX] {
        if let Some(r) = s.val("Ratio::int", &n, || Ratio::int(n)) {
            ratios.push(r);
        }
    }
    for a in &ratios {
        s.val("Ratio::numerator", a, || a.numerator());
        s.val("Ratio::denominator", a, || a.denominator());
        s.val("Ratio::is_negative", a, || a.is_negative());
        s.call("Ratio::to_f64", a, || a.to_f64());
        for &p in &places {
            for tie in [Tie::Even, Tie::Up] {
                s.call("Ratio::round", &(a, p, tie), || a.round(p, tie));
            }
        }
        for b in &ratios {
            s.call("Ratio::checked_add", &(a, b), || a.checked_add(*b));
            s.call("Ratio::checked_sub", &(a, b), || a.checked_sub(*b));
            s.call("Ratio::checked_mul", &(a, b), || a.checked_mul(*b));
            s.call("Ratio::checked_div", &(a, b), || a.checked_div(*b));
        }
    }
    for side in SIDES {
        s.val("Side::as_csv", &side, || side.as_csv());
    }
    let provenances = [
        Provenance::HandbookTable,
        Provenance::HandbookConstruction,
        Provenance::SpecificationTable,
        Provenance::SpecificationConstruction,
        Provenance::Table,
        Provenance::Formula,
        Provenance::Standard,
        Provenance::TwoPublishers(RestsOn::PitchDiameterTolerance),
        Provenance::ReferencePage(RestsOn::PitchDiameterTolerance),
    ];
    for p in provenances {
        if let Some(text) = s.val("Provenance::as_csv", &p, || p.as_csv()) {
            assert_eq!(Provenance::from_csv(&text), Some(p));
        }
    }
    for b in [
        Basis::StatedInAFreeSource,
        Basis::StatedDetailsInferred,
        Basis::InferredFromTheNumbers,
        Basis::NoRuleATrueInput,
    ] {
        s.val("Basis::words", &b, || b.words());
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The inch screw threads
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn unified() {
    use crate::threads::unified::{
        self, oracle, Class, Options, Quantity, Series, Size, Spelling, Thread, Tpi,
    };
    let mut s = Sweep::new("unified");
    let options = [
        Options::default(),
        Options {
            length_of_engagement: None,
            as_printed: false,
        },
    ];
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || unified::find(d, n));
            if let Some(Ok(b)) = s.call("basic", &(d, n), || unified::basic(d, n)) {
                s.basic(
                    "basic",
                    &(d, n),
                    [b.minor_internal, b.minor_external],
                    b.pitch_diameter,
                    b.major,
                    None,
                );
            }
            for series in [Series::Unc, Series::Uns, Series::Un8] {
                s.call("find_in", &(d, n, series), || {
                    unified::find_in(series, d, n)
                });
                s.call("pitch_tolerance_2a", &(d, n, series), || {
                    unified::pitch_tolerance_2a(d, n, series)
                });
                s.call("engagement", &(d, n, series), || {
                    unified::engagement(d, n, series)
                });
            }
            for c in Class::ALL {
                for series in [Series::Unc, Series::Uns, Series::Un8] {
                    for o in options {
                        if let Some(Ok(l)) =
                            s.call("limits", &(d, n, c), || unified::limits(d, n, series, c, o))
                        {
                            s.limits("limits", &(d, n, c), &l.limits);
                        }
                    }
                }
            }
        }
    }
    for &d in &few() {
        for &n in &few() {
            for &e in &few() {
                let o = Options {
                    length_of_engagement: Some(e),
                    as_printed: true,
                };
                if let Some(Ok(l)) = s.call("limits", &(d, n, e), || {
                    unified::limits(d, n, Series::Un4, Class::A2, o)
                }) {
                    s.limits("limits", &(d, n, e), &l.limits);
                }
            }
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::symbol", &series, || series.symbol());
        s.call("Series::constant_pitch", &series, || {
            series.constant_pitch()
        });
        s.val("Series::table_pairs", &series, || {
            series.table_pairs().len()
        });
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
        s.val("oracle::family_id", &series, || oracle::family_id(series));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for q in Quantity::ALL {
        s.val("Quantity::name", &q, || q.name());
    }
    for &u in &whole() {
        s.call("Size::number", &u, || Size::number(tiny(u)));
        s.call("Size::sixteenths", &u, || Size::sixteenths(u));
        let size = Size::from_ten_thousandths(u);
        s.val("Size::from_ten_thousandths", &u, || size);
        s.val("Size::ten_thousandths", &u, || size.ten_thousandths());
        s.val("Size::inches", &u, || size.inches());
        s.call("Size::number_size", &u, || size.number_size());
        for sp in [Spelling::Spaced, Spelling::Hyphenated] {
            s.val("Size::label", &(u, sp), || size.label(sp));
        }
        let tpi = Tpi::from_halves(u);
        s.val("Tpi::from_halves", &u, || tpi);
        s.val("Tpi::whole", &u, || Tpi::whole(small(u)).value());
        s.val("Tpi::halves", &u, || tpi.halves());
        s.val("Tpi::value", &u, || tpi.value());
        s.val("Tpi::label", &u, || tpi.label(Spelling::Spaced));
        for &v in &[0u32, 1, 26, 40, 64, 4000, u32::MAX] {
            for series in [Series::Unc, Series::Uns, Series::Un16] {
                let made = s.call("Thread::new", &(u, v, series), || {
                    Thread::new(series, size, Tpi::from_halves(v))
                });
                if let Some(Some(t)) = made {
                    for c in Class::ALL {
                        if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                            s.limits("Thread::limits", &(t, c), &l.limits);
                        }
                    }
                }
            }
        }
    }
    let all = unified::all_threads();
    s.val("all_threads", &(), || all.len());
    let mut names = sample(&all, 60, |t| t.designation());
    names.extend(sample(&all, 30, |t| {
        t.designation_spelled(Spelling::Hyphenated)
    }));
    for t in texts(&names) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Size::parse", &l, || Size::parse(&t));
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    let file: Vec<Thread> = s
        .val(
            "oracle::limits_file_threads",
            &(),
            oracle::limits_file_threads,
        )
        .unwrap_or_default()
        .into_iter()
        .collect();
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::size", &t, || t.size());
        s.val("Thread::tpi_exact", &t, || t.tpi_exact());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::diameter_in", &t, || t.diameter_in());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::designation_spelled", &t, || {
            t.designation_spelled(Spelling::Spaced)
        });
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::omitted_from_table_2_21", &t, || {
            t.omitted_from_table_2_21()
        });
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_internal, b.minor_external],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.val("oracle::designation", &t, || oracle::designation(t));
        s.val("oracle::nominal", &t, || oracle::nominal(t));
        s.val("oracle::catalogue_pitch_places", &t, || {
            oracle::catalogue_pitch_places(t)
        });
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            s.val("Thread::printed_in", &(t, c), || t.printed_in(c));
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                if file.contains(&t) {
                    s.val("oracle::limits_from", &(t, c), || {
                        oracle::limits_from(t, c, &l)
                    });
                }
            }
        }
        if let Some(Ok(e)) = s.call("engagement", &t, || {
            unified::engagement(t.diameter_in(), t.tpi(), t.series())
        }) {
            s.call("oracle::engagement_basis", &t, || {
                oracle::engagement_basis(e)
            });
        }
    }
    s.finish();
}

#[test]
fn unj() {
    use crate::threads::unified::{self, Size, Spelling, Tpi};
    use crate::threads::unj::{self, oracle, Class, Options, Quantity, Series, Thread};
    let mut s = Sweep::new("unj");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || unj::find(d, n));
            if let Some(Ok(b)) = s.call("basic", &(d, n), || unj::basic(d, n)) {
                s.basic(
                    "basic",
                    &(d, n),
                    [b.minor_internal, b.minor_external],
                    b.pitch_diameter,
                    b.major,
                    None,
                );
            }
            s.call("find_in", &(d, n), || unj::find_in(Series::ALL[0], d, n));
            for c in Class::ALL {
                for o in [Options::default(), Options { as_printed: false }] {
                    if let Some(Ok(l)) = s.call("limits", &(d, n, c), || {
                        unj::limits(d, n, unified::Series::Unf, c, o)
                    }) {
                        s.limits("limits", &(d, n, c), &l.limits);
                    }
                }
            }
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::symbol", &series, || series.symbol());
        s.val("Series::table", &series, || series.table());
        s.val("Series::unified", &series, || series.unified());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
        s.val("Class::factor", &c, || c.factor());
    }
    for q in Quantity::ALL {
        s.val("Quantity::name", &q, || q.name());
    }
    for &u in &whole() {
        for &v in &[0u32, 1, 26, 40, 64, 4000, u32::MAX] {
            for series in Series::ALL {
                let size = Size::from_ten_thousandths(u);
                let made = s.call("Thread::new", &(u, v, series), || {
                    Thread::new(series, size, Tpi::from_halves(v))
                });
                if let Some(Some(t)) = made {
                    for c in Class::ALL {
                        if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                            s.limits("Thread::limits", &(t, c), &l.limits);
                        }
                    }
                }
            }
        }
    }
    let all = unj::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    s.val("oracle::limits_file_threads", &(), || {
        oracle::limits_file_threads().len()
    });
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::size", &t, || t.size());
        s.val("Thread::tpi_exact", &t, || t.tpi_exact());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::diameter_in", &t, || t.diameter_in());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::designation_fractional", &t, || {
            t.designation_fractional(Spelling::Hyphenated)
        });
        s.call("Thread::unified", &t, || t.unified());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_internal, b.minor_external],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.val("oracle::collected", &t, || oracle::collected(t));
        s.val("oracle::designation", &t, || oracle::designation(t));
        s.val("oracle::nominal", &t, || oracle::nominal(t));
        s.val("oracle::catalogue_pitch_places", &t, || {
            oracle::catalogue_pitch_places(t)
        });
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                s.call("oracle::engagement_basis", &(t, c), || {
                    oracle::engagement_basis(&l)
                });
                s.val("oracle::limits_from", &(t, c), || oracle::limits_from(&l));
            }
        }
    }
    s.finish();
}

#[test]
fn sti() {
    use crate::threads::sti::{self, oracle, Class, Options, Series, Thread};
    let mut s = Sweep::new("sti");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || sti::find(d, n));
            s.call("find_metric", &(d, n), || sti::find_metric(d, n));
            for c in Class::ALL {
                for o in [Options::default(), Options { as_printed: false }] {
                    if let Some(Ok(l)) = s.call("limits", &(d, n, c), || sti::limits(d, n, c, o)) {
                        s.limits("limits", &(d, n, c), &l.limits);
                    }
                }
            }
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::is_inch", &series, || series.is_inch());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    s.val("metric_coarse_sizes", &(), || {
        sti::metric_coarse_sizes().len()
    });
    s.val("oracle::limits_file_threads", &(), || {
        oracle::limits_file_threads().len()
    });
    let all = sti::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::unit", &t, || t.unit());
        s.val("Thread::nominal_diameter", &t, || t.nominal_diameter());
        s.val("Thread::pitch", &t, || t.pitch());
        s.call("Thread::tpi", &t, || t.tpi());
        s.call("Thread::screw", &t, || t.screw());
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::inactive_for_new_design", &t, || {
            t.inactive_for_new_design()
        });
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor, b.minor],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        s.val("oracle::evidence", &t, || oracle::evidence(t));
        s.val("oracle::grade", &t, || oracle::grade(t));
        s.val("oracle::publishers", &t, || oracle::publishers(t));
        s.val("oracle::tap_drill_from", &t, || oracle::tap_drill_from(t));
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
            }
        }
    }
    s.finish();
}

#[test]
fn whitworth() {
    use crate::threads::whitworth::{
        self, oracle, Class, Fit, Series, Thread, MISPRINTS_NOT_FOLLOWED,
    };
    let mut s = Sweep::new("whitworth");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || whitworth::find(d, n));
            s.call("find_ba", &(d, n), || whitworth::find_ba(d, n));
            if let Some(Ok(b)) = s.call("basic", &(d, n), || whitworth::basic(d, n)) {
                s.basic(
                    "basic",
                    &(d, n),
                    [b.minor, b.minor],
                    b.pitch_diameter,
                    b.major,
                    None,
                );
            }
            s.call("american_truncated_crests", &(d, n), || {
                whitworth::american_truncated_crests(d, n)
            });
            for f in Fit::ALL {
                s.call("pitch_tolerance", &(d, n, f), || {
                    whitworth::pitch_tolerance(d, n, f)
                });
            }
            for c in Class::ALL {
                if let Some(Ok(l)) = s.call("limits_by_rule", &(d, n, c), || {
                    whitworth::limits_by_rule(d, n, c)
                }) {
                    s.limits("limits_by_rule", &(d, n, c), &l.limits);
                }
            }
        }
    }
    for u in [0u8, 1, 10, 25, 26, 27, 255] {
        s.call("ba_rule_pitch", &u, || whitworth::ba_rule_pitch(u));
        s.call("Thread::ba", &u, || Thread::ba(u));
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::title", &series, || series.title());
        s.val("Series::unit", &series, || series.unit());
        s.call("Series::handbook_table_range", &series, || {
            series.handbook_table_range()
        });
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::family_id", &series, || oracle::family_id(series));
        s.val("oracle::series_id", &series, || oracle::series_id(series));
        for &u in &whole() {
            let made = s.call("Thread::inch", &(series, u), || {
                Thread::inch(series, small(u))
            });
            if let Some(Some(t)) = made {
                for c in Class::ALL {
                    if let Some(Ok(l)) =
                        s.call("Thread::limits_by_rule", &(t, c), || t.limits_by_rule(c))
                    {
                        s.limits("Thread::limits_by_rule", &(t, c), &l.limits);
                    }
                }
            }
        }
    }
    for f in Fit::ALL {
        s.val("Fit::name", &f, || f.name());
        s.val("Fit::number", &f, || f.number());
        s.val("Fit::has_allowance", &f, || f.has_allowance());
        for side in SIDES {
            let c = s
                .val("Class::new", &(f, side), || Class::new(f, side))
                .unwrap();
            s.val("Class::fit", &c, || c.fit());
            s.val("Class::side", &c, || c.side());
            s.val("Class::name", &c, || c.name());
        }
    }
    for m in &MISPRINTS_NOT_FOLLOWED {
        s.val("oracle::misprint_note", m, || oracle::misprint_note(m));
    }
    s.val("oracle::limits_file_threads", &(), || {
        oracle::limits_file_threads().len()
    });
    let all = whitworth::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Fit::from_name", &l, || Fit::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
        for side in SIDES {
            s.call("Class::from_name_and_side", &(&l, side), || {
                Class::from_name_and_side(&t, side)
            });
        }
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::unit", &t, || t.unit());
        s.call("Thread::ba_number", &t, || t.ba_number());
        s.call("Thread::thirty_seconds", &t, || t.thirty_seconds());
        s.call("Thread::tpi", &t, || t.tpi());
        s.call("Thread::diameter_in", &t, || t.diameter_in());
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::in_handbook_tables", &t, || t.in_handbook_tables());
        s.val("Thread::to_be_dispensed_with", &t, || {
            t.to_be_dispensed_with()
        });
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor, b.minor],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.call("Thread::american_truncated_crests", &t, || {
            t.american_truncated_crests()
        });
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        s.val("oracle::nominal", &t, || oracle::nominal(t));
        s.val("oracle::designation", &t, || oracle::designation(t));
        s.val("Thread::classes", &t, || t.classes());
        for c in Class::ALL {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                s.val("oracle::note", &(t, c), || oracle::note(&l));
            }
            if let Some(Ok(l)) = s.call("Thread::limits_by_rule", &(t, c), || t.limits_by_rule(c)) {
                s.limits("Thread::limits_by_rule", &(t, c), &l.limits);
            }
        }
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The power transmission and hose threads
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn acme() {
    use crate::threads::acme::{self, oracle, Class, Quantity, Series, Thread, KEPT_AS_PRINTED};
    let mut s = Sweep::new("acme");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || acme::find(d, n));
            for series in Series::ALL {
                s.call("find_in", &(d, n, series), || acme::find_in(series, d, n));
                if let Some(Ok(b)) = s.call("basic", &(d, n, series), || acme::basic(series, d, n))
                {
                    s.basic(
                        "basic",
                        &(d, n, series),
                        [b.minor, b.minor],
                        b.pitch_diameter,
                        b.major,
                        None,
                    );
                }
            }
            for c in Class::ALL {
                for side in SIDES {
                    for series in Series::ALL {
                        let r = s.call("limits", &(d, n, c, side), || {
                            acme::limits(series, d, n, c, side)
                        });
                        if let Some(Ok(l)) = r {
                            s.limits("limits", &(d, n, c, side), &l.limits);
                        }
                    }
                }
            }
        }
        s.val("crest_clearance", &d, || acme::crest_clearance(d));
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
        s.call("oracle::engagement_basis", &series, || {
            oracle::engagement_basis(series)
        });
        for c in Class::ALL {
            s.val("Class::in_series", &(c, series), || c.in_series(series));
        }
    }
    for c in Class::ALL {
        s.val("factors", &c, || acme::factors(c));
        s.val("Class::name", &c, || c.name());
        s.val("Class::is_centralizing", &c, || c.is_centralizing());
        s.val("Class::on_reduced_diameter", &c, || c.on_reduced_diameter());
        s.val("Class::internal_mates", &c, || c.internal_mates());
        s.val("Class::external_mates", &c, || c.external_mates());
        for i in Class::ALL {
            s.val("Class::goes_with", &(c, i), || c.goes_with(i));
        }
    }
    for k in &KEPT_AS_PRINTED {
        s.call("PrintedCell::value", k, || k.value());
        s.val("Quantity::words", &k.quantity, || k.quantity.words());
    }
    s.val("Quantity::words", &(), || {
        Quantity::words(KEPT_AS_PRINTED[0].quantity)
    });
    for &u in &whole() {
        for &v in &whole() {
            for series in Series::ALL {
                s.call("Thread::new", &(u, v, series), || {
                    Thread::new(series, u, small(v))
                });
            }
        }
    }
    let all = acme::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::diameter_in", &t, || t.diameter_in());
        s.val("Thread::ten_thousandths", &t, || t.ten_thousandths());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::tpi_whole", &t, || t.tpi_whole());
        s.call("Thread::fitting_size", &t, || t.fitting_size());
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor, b.minor],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            for side in SIDES {
                if let Some(Ok(l)) = s.call("Thread::limits", &(t, c, side), || t.limits(c, side)) {
                    s.limits("Thread::limits", &(t, c, side), &l.limits);
                    s.call("oracle::centralizing_note", &(t, c), || {
                        oracle::centralizing_note(&l)
                    });
                }
            }
        }
    }
    s.finish();
}

#[test]
fn buttress() {
    use crate::threads::buttress::{
        self, oracle, Class, Series, Thread, Tpi, Wall, KEPT_AS_PRINTED,
    };
    use crate::threads::trapezoidal::Pitch;
    let mut s = Sweep::new("buttress");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || buttress::find(d, n));
            s.call("find_metric", &(d, n), || buttress::find_metric(d, n));
            if let Some(Ok(b)) = s.call("inch_basic", &(d, n), || buttress::inch_basic(d, n)) {
                s.basic(
                    "inch_basic",
                    &(d, n),
                    [b.minor_external, b.minor_internal],
                    b.pitch_diameter,
                    b.major,
                    b.major_internal,
                );
            }
            if let Some(Ok(b)) = s.call("metric_basic", &(d, n), || buttress::metric_basic(d, n)) {
                s.basic(
                    "metric_basic",
                    &(d, n),
                    [b.minor_external, b.minor_internal],
                    b.pitch_diameter,
                    b.major,
                    b.major_internal,
                );
            }
            for c in Class::ALL {
                if let Some(Ok(t)) =
                    s.call("tolerances", &(d, n, c), || buttress::tolerances(d, n, c))
                {
                    s.val("Tolerances::provenance", &(d, n, c), || t.provenance());
                    s.val("TableValue::from_table", &(d, n, c), || {
                        t.pitch_diameter_from.from_table()
                    });
                    s.val("TableValue::from_table", &(d, n, c), || {
                        t.allowance_from.from_table()
                    });
                    for x in [t.pitch_diameter, t.crest, t.allowance] {
                        s.positive("tolerances", &(d, n, c), x);
                    }
                }
                for side in SIDES {
                    if let Some(Ok(l)) = s.call("limits", &(d, n, c, side), || {
                        buttress::limits(d, n, c, side)
                    }) {
                        s.limits("limits", &(d, n, c, side), &l.limits);
                    }
                    let r = s.call("limits_with", &(d, n, c, side), || {
                        buttress::limits_with(d, n, c, side, Wall::ThinTubing)
                    });
                    if let Some(Ok(l)) = r {
                        s.limits("limits_with", &(d, n, c, side), &l.limits);
                    }
                }
            }
        }
        s.call("range_of", &d, || buttress::range_of(d));
        s.call("Tpi::from_f64", &d, || Tpi::from_f64(d));
        for t in Tpi::ALL {
            s.val("is_suggested", &(d, t), || buttress::is_suggested(d, t));
        }
    }
    for w in [Wall::Adequate, Wall::ThinTubing] {
        s.val("Wall::root_factor", &w, || w.root_factor());
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::threads", &series, || series.threads().len());
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::word", &c, || c.word());
        s.val("Class::factor", &c, || c.factor());
    }
    for k in &KEPT_AS_PRINTED {
        s.val("PrintedCell::printed_in", k, || k.printed_in());
        s.call("PrintedCell::formula_units", k, || k.formula_units());
    }
    for range in [0usize, 1, 8, 9, 100, usize::MAX] {
        s.call("diameter_increment", &range, || {
            buttress::diameter_increment(range)
        });
        for t in Tpi::ALL {
            for c in Class::ALL {
                s.call("formula_units", &(range, t, c), || {
                    buttress::formula_units(range, t, c)
                });
                s.val("is_printed", &(range, t, c), || {
                    buttress::is_printed(c, range, t)
                });
            }
        }
    }
    for t in Tpi::ALL {
        s.call("pitch_increment", &t, || buttress::pitch_increment(t));
        s.val("Tpi::quarters", &t, || t.quarters());
        s.val("Tpi::value", &t, || t.value());
        s.val("Tpi::index", &t, || t.index());
        s.val("Tpi::label", &t, || t.label());
        s.val("oracle::tpi_g", &t, || oracle::tpi_g(t));
    }
    for &u in &whole() {
        s.call("Tpi::from_quarters", &u, || Tpi::from_quarters(small(u)));
        for t in Tpi::ALL {
            s.call("Thread::inch", &(u, t), || Thread::inch(u, t));
        }
        for p in Pitch::ALL {
            s.val("metric_rule_gives", &(u, p), || {
                buttress::metric_rule_gives(small(u), p)
            });
            s.call("Thread::metric", &(u, p), || Thread::metric(small(u), p));
        }
    }
    s.val("oracle::collected_threads", &(), || {
        oracle::collected_threads().len()
    });
    let all = buttress::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::in_series", &t, || t.in_series());
        s.val("Thread::major_diameter", &t, || t.major_diameter());
        s.call("Thread::ten_thousandths", &t, || t.ten_thousandths());
        s.call("Thread::tpi", &t, || t.tpi());
        s.call("Thread::metric_pitch", &t, || t.metric_pitch());
        s.val("Thread::nominal", &t, || t.nominal());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_external, b.minor_internal],
                b.pitch_diameter,
                b.major,
                b.major_internal,
            );
        }
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            for side in SIDES {
                if let Some(Ok(l)) = s.call("Thread::limits", &(t, c, side), || t.limits(c, side)) {
                    s.limits("Thread::limits", &(t, c, side), &l.limits);
                    s.val("ClassLimits::allowance", &(t, c), || l.allowance());
                    s.val("ClassLimits::kept_as_printed", &(t, c), || {
                        l.kept_as_printed().len()
                    });
                    s.call("ClassLimits::misprint_not_followed", &(t, c), || {
                        l.misprint_not_followed()
                    });
                    s.val("oracle::note", &(t, c), || oracle::note(&l));
                }
                let r = s.call("Thread::limits_with", &(t, c, side), || {
                    t.limits_with(c, side, Wall::ThinTubing)
                });
                if let Some(Ok(l)) = r {
                    s.limits("Thread::limits_with", &(t, c, side), &l.limits);
                }
            }
        }
    }
    s.finish();
}

#[test]
fn hose() {
    use crate::threads::hose::{self, oracle, Class, HoseSize, Series, Thread};
    use crate::threads::pipe::{Size, Spelling};
    let mut s = Sweep::new("hose");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || hose::find(d, n));
            s.call("tolerances", &(d, n), || hose::tolerances(d, n));
        }
    }
    for &d in &few() {
        for &n in &few() {
            for &a in &few() {
                for c in Class::ALL {
                    if let Some(Ok(l)) =
                        s.call("limits", &(d, n, a, c), || hose::limits(d, n, a, c))
                    {
                        s.limits("limits", &(d, n, a, c), &l.limits);
                    }
                }
            }
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::threads", &series, || series.threads().len());
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for &u in &whole() {
        let ps = Size::sixteenths(u);
        for &a in &few() {
            for c in Class::ALL {
                if let Some(Ok(l)) =
                    s.call("npsh_limits", &(u, a, c), || hose::npsh_limits(ps, a, c))
                {
                    s.limits("npsh_limits", &(u, a, c), &l.limits);
                }
            }
        }
        if let Some(Some(h)) = s.call("HoseSize::sixteenths", &u, || HoseSize::sixteenths(u)) {
            s.val("HoseSize::in_sixteenths", &h, || h.in_sixteenths());
            s.val("HoseSize::inches", &h, || h.inches());
            s.val("HoseSize::as_pipe_size", &h, || h.as_pipe_size());
            s.val("HoseSize::label", &h, || h.label(Spelling::Hyphenated));
            s.val("oracle::decimal_nominal", &h, || oracle::decimal_nominal(h));
            for &v in &whole() {
                for series in Series::ALL {
                    s.call("Thread::new", &(u, v, series), || Thread::new(series, h, v));
                }
            }
        }
    }
    let all = hose::all_threads();
    s.val("all_threads", &(), || all.len());
    s.val("oracle::database_threads", &(), || {
        oracle::database_threads().len()
    });
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("HoseSize::parse", &l, || HoseSize::parse(&t));
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::hose_size", &t, || t.hose_size());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::tpi_halves", &t, || t.tpi_halves());
        s.call("Thread::pipe_size", &t, || t.pipe_size());
        s.val("Thread::designation", &t, || t.designation());
        s.val("oracle::series_id", &t, || oracle::series_id(t));
        s.val("oracle::designation", &t, || oracle::designation(t));
        if let Some(Some(row)) = s.call("Thread::table_row", &t, || t.table_row()) {
            s.val("oracle::database_hose_sizes", &t, || {
                oracle::database_hose_sizes(row)
            });
            s.val("oracle::hose_sizes_text", &t, || {
                oracle::hose_sizes_text(row)
            });
        }
        if let Some(service) = s.val("Thread::service", &t, || t.service()) {
            s.val("Service::words", &t, || service.words());
        }
        s.call("Thread::tolerances", &t, || t.tolerances());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor, b.minor],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
            }
        }
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The metric threads
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn metric() {
    use crate::threads::metric::iso965::{self, Position, Tolerance};
    use crate::threads::metric::{self, oracle, Class, Profile, Series, Thread};
    let mut s = Sweep::new("metric");
    let grades = [0u8, 3, 4, 5, 6, 7, 8, 9, 10, 255];
    for &d in &numbers() {
        for &p in &numbers() {
            for profile in [Profile::M, Profile::Mj] {
                s.call("find", &(d, p, profile), || metric::find(profile, d, p));
                if let Some(Ok(b)) =
                    s.call("basic", &(d, p, profile), || metric::basic(profile, d, p))
                {
                    s.basic(
                        "basic",
                        &(d, p),
                        [b.minor_internal, b.minor_external],
                        b.pitch_diameter,
                        b.major,
                        None,
                    );
                }
                for c in Class::ALL {
                    if let Some(Ok(l)) =
                        s.call("limits", &(d, p, c), || metric::limits(profile, d, p, c))
                    {
                        s.limits("limits", &(d, p, c), &l.limits);
                    }
                }
            }
            for series in Series::ALL {
                s.call("find_in", &(d, p, series), || metric::find_in(series, d, p));
            }
            s.call("iso965::pitch_tolerance_row", &(d, p), || {
                iso965::pitch_tolerance_row(d, p)
            });
            s.call("iso965::pitch_tolerance_grade_6", &(d, p), || {
                iso965::pitch_tolerance_grade_6(d, p, 1.0)
            });
            s.call("iso965::pitch_tolerance_grade_6", &(d, p), || {
                iso965::pitch_tolerance_grade_6(1.0, d, p)
            });
            for pos in Position::ALL {
                s.call("iso965::rule_deviation", &(d, pos), || {
                    iso965::rule_deviation(d, pos)
                });
                s.call("iso965::table_deviation", &(d, pos), || {
                    iso965::table_deviation(d, pos)
                });
            }
            for side in SIDES {
                for g in [0u8, 4, 6, 9, 255] {
                    s.call("iso965::rule_pitch_tolerance", &(d, p, side, g), || {
                        iso965::rule_pitch_tolerance(d, p, side, g)
                    });
                    s.call("iso965::table_pitch_tolerance", &(d, p, side, g), || {
                        iso965::table_pitch_tolerance(d, p, side, g)
                    });
                }
            }
        }
        s.call("iso965::major_tolerance_grade_6", &d, || {
            iso965::major_tolerance_grade_6(d)
        });
        s.call("iso965::minor_tolerance_grade_6", &d, || {
            iso965::minor_tolerance_grade_6(d)
        });
        s.call("iso965::range_of", &d, || iso965::range_of(d));
        for side in SIDES {
            for g in grades {
                s.call("iso965::rule_crest_tolerance", &(d, side, g), || {
                    iso965::rule_crest_tolerance(d, side, g)
                });
                s.call("iso965::table_crest_tolerance", &(d, side, g), || {
                    iso965::table_crest_tolerance(d, side, g)
                });
            }
        }
    }
    let ranges = [
        (0u32, 0u32),
        (0, 1),
        (100, 140),
        (140, 100),
        (560, 1120),
        (18_000, 35_500),
        (u32::MAX, u32::MAX),
    ];
    for range in ranges {
        for pitch in [0u16, 1, 20, 125, 800, u16::MAX] {
            for side in SIDES {
                for g in grades {
                    let ctx = (range, pitch, side, g);
                    s.call("iso965::row_pitch_tolerance", &ctx, || {
                        iso965::row_pitch_tolerance(range, pitch, side, g)
                    });
                    s.call("iso965::restored_cell", &ctx, || {
                        iso965::restored_cell(range, pitch, side, g)
                    });
                    s.call("iso965::pitch_tolerance_standing", &ctx, || {
                        iso965::pitch_tolerance_standing(range, pitch, side, g)
                    });
                    s.val("oracle::breaks_the_step", &ctx, || {
                        oracle::breaks_the_step(range, pitch, side, g)
                    });
                }
            }
        }
    }
    for pos in Position::ALL {
        s.val("iso965::Position::letter", &pos, || pos.letter());
        s.val("iso965::Position::side", &pos, || pos.side());
        for pg in grades {
            for cg in grades {
                if let Some(Some(c)) =
                    s.call("Class::new", &(pos, pg, cg), || Class::new(pos, pg, cg))
                {
                    s.val("Class::position", &c, || c.position());
                    s.val("Class::pitch_grade", &c, || c.pitch_grade());
                    s.val("Class::crest_grade", &c, || c.crest_grade());
                    s.val("Class::side", &c, || c.side());
                    s.val("Class::name", &c, || c.name());
                }
            }
        }
    }
    for c in [
        '\u{0}',
        'G',
        'g',
        'e',
        'f',
        'h',
        'H',
        'E',
        '\u{ff47}',
        '\u{10ffff}',
        '6',
    ] {
        s.call("iso965::Position::from_letter", &c, || {
            Position::from_letter(c)
        });
    }
    for side in SIDES {
        for t in [Tolerance::crest(side), Tolerance::pitch(side)] {
            s.val("iso965::Tolerance::crest", &side, || Tolerance::crest(side));
            s.val("iso965::Tolerance::pitch", &side, || Tolerance::pitch(side));
            s.val("iso965::Tolerance::symbol", &t, || t.symbol());
            for g in grades {
                s.val("iso965::Tolerance::has_grade", &(t, g), || t.has_grade(g));
                s.call("iso965::Tolerance::from_pitch", &(t, g), || t.from_pitch(g));
                s.val("oracle::column", &(t, g), || oracle::column(t, g));
            }
        }
    }
    for profile in [Profile::M, Profile::Mj] {
        s.val("Profile::symbol", &profile, || profile.symbol());
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::profile", &series, || series.profile());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
        for &u in &whole() {
            for &v in &whole() {
                let made = s.call("Thread::new", &(series, u, v), || Thread::new(series, u, v));
                if let Some(Some(t)) = made {
                    for c in [Class::ALL[3], Class::ALL[20]] {
                        if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                            s.limits("Thread::limits", &(t, c), &l.limits);
                        }
                    }
                }
            }
        }
    }
    s.val("oracle::limits_file_sizes", &(), || {
        oracle::limits_file_sizes().len()
    });
    let all = metric::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::profile", &t, || t.profile());
        s.val("Thread::diameter_hundredths", &t, || {
            t.diameter_hundredths()
        });
        s.val("Thread::pitch_hundredths", &t, || t.pitch_hundredths());
        s.val("Thread::diameter", &t, || t.diameter());
        s.val("Thread::pitch", &t, || t.pitch());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_internal, b.minor_external],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.val("oracle::family_id", &t, || oracle::family_id(t));
        s.val("oracle::designation", &t, || oracle::designation(t));
        s.val("oracle::nominal", &t, || oracle::nominal(t));
        s.val("oracle::file_classes", &t, || oracle::file_classes(t));
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                s.val("oracle::note", &(t, c), || oracle::note(t, &l));
            }
        }
    }
    s.finish();
}

#[test]
fn trapezoidal() {
    use crate::threads::trapezoidal::{
        self, oracle, Band, Class, Pitch, Position, Series, Source, Thread,
    };
    let mut s = Sweep::new("trapezoidal");
    let positions = [Position::H, Position::E, Position::C];
    let grades = [0u8, 4, 6, 7, 8, 9, 10, 255];
    for &d in &numbers() {
        for &p in &numbers() {
            s.call("find", &(d, p), || trapezoidal::find(d, p));
            for c in Class::ALL {
                if let Some(Ok(l)) = s.call("limits", &(d, p, c), || trapezoidal::limits(d, p, c)) {
                    s.limits("limits", &(d, p, c), &l.limits);
                }
            }
        }
        s.call("Band::of", &d, || Band::of(d));
        s.call("Pitch::from_mm", &d, || Pitch::from_mm(d));
        if let Some(Some(ac)) = s.call("crest_clearance_mm", &d, || {
            trapezoidal::crest_clearance_mm(d)
        }) {
            s.positive("crest_clearance_mm", &d, ac);
        }
        for p in Pitch::ALL {
            if let Some(Ok(b)) = s.call("basic", &(d, p), || trapezoidal::basic(d, p)) {
                s.basic(
                    "basic",
                    &(d, p),
                    [b.minor_external, b.minor_internal],
                    b.pitch_diameter,
                    b.major,
                    Some(b.major_internal),
                );
            }
            for side in SIDES {
                for g in grades {
                    s.call("pitch_tolerance", &(d, p, side, g), || {
                        trapezoidal::pitch_tolerance(d, p, side, g)
                    });
                }
            }
            for pos in positions {
                for g in grades {
                    s.call("bolt_minor_tolerance", &(d, p, pos, g), || {
                        trapezoidal::bolt_minor_tolerance(d, p, pos, g)
                    });
                }
            }
        }
    }
    for b in Band::ALL {
        s.val("Band::limits", &b, || b.limits());
        for p in Pitch::ALL {
            s.val("raw_pitch_tolerance_6", &(b, p), || {
                trapezoidal::raw_pitch_tolerance_6(b, p)
            });
            for g in grades {
                for side in SIDES {
                    s.call("pitch_tolerance_by_rule", &(b, p, side, g), || {
                        trapezoidal::pitch_tolerance_by_rule(b, p, side, g)
                    });
                }
                for pos in positions {
                    s.call("bolt_minor_tolerance_by_rule", &(b, p, pos, g), || {
                        trapezoidal::bolt_minor_tolerance_by_rule(b, p, pos, g)
                    });
                }
            }
        }
    }
    for src in [
        Source::Iso2903Table5,
        Source::Iso2903Part2Draft,
        Source::ReferenceChart,
        Source::Iso965InsteadOfChart,
    ] {
        s.val("Source::on_iso_pages", &src, || src.on_iso_pages());
    }
    for p in Pitch::ALL {
        s.val("Pitch::um", &p, || p.um());
        s.val("Pitch::mm", &p, || p.mm());
        s.val("Pitch::label", &p, || p.label());
        s.val("raw_values", &p, || trapezoidal::raw_values(p));
        s.val("crest_clearance_um", &p, || {
            trapezoidal::crest_clearance_um(p)
        });
        s.call("nut_minor_tolerance", &p, || {
            trapezoidal::nut_minor_tolerance(p)
        });
        s.call("bolt_major_tolerance", &p, || {
            trapezoidal::bolt_major_tolerance(p)
        });
        for pos in positions {
            s.call("deviation", &(p, pos), || trapezoidal::deviation(pos, p));
        }
    }
    for pos in positions {
        s.val("Position::letter", &pos, || pos.letter());
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::grade", &c, || c.grade());
        s.val("Class::position", &c, || c.position());
        s.val("Class::side", &c, || c.side());
        s.val("Class::diameters", &c, || c.diameters());
    }
    for &u in &whole() {
        s.call("Pitch::from_um", &u, || Pitch::from_um(u));
        s.val("is_plan_diameter", &u, || {
            trapezoidal::is_plan_diameter(small(u))
        });
        if let Some(Some(line)) = s.call("plan_line", &u, || trapezoidal::plan_line(small(u))) {
            s.val("PlanLine::pitches", &u, || line.pitches());
            s.val("PlanLine::preferred", &u, || line.preferred());
        }
        for p in Pitch::ALL {
            s.call("Thread::new", &(u, p), || Thread::new(small(u), p));
        }
    }
    s.val("plan", &(), || trapezoidal::plan().len());
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
    }
    s.call(
        "oracle::limits_file_threads",
        &(),
        oracle::limits_file_threads,
    );
    let all: Vec<Thread> = Series::ALL
        .iter()
        .flat_map(|series| {
            s.val("Series::threads", series, || series.threads())
                .unwrap_or_default()
        })
        .collect();
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::diameter", &t, || t.diameter());
        s.val("Thread::diameter_mm", &t, || t.diameter_mm());
        s.val("Thread::pitch", &t, || t.pitch());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_external, b.minor_internal],
                b.pitch_diameter,
                b.major,
                Some(b.major_internal),
            );
        }
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                s.val("oracle::has_note", &(t, c), || oracle::has_note(&l));
            }
        }
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The families with no classes
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn knuckle() {
    use crate::threads::knuckle::{self, oracle, Class, Series, Thread};
    let mut s = Sweep::new("knuckle");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || knuckle::find(d, n));
        }
        for tpi in [0u8, 1, 4, 6, 8, 10, 255] {
            s.call("basic", &(d, tpi), || knuckle::basic(d, tpi));
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
        for run in s
            .val("Series::runs", &series, || series.runs())
            .unwrap_or_default()
        {
            for &u in &whole() {
                s.val("Run::holds", &(run, u), || run.holds(small(u)));
            }
        }
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for d in (0..=u16::MAX).step_by(97).chain(0..=300) {
        s.call("band_tpi", &d, || knuckle::band_tpi(d));
        s.call("series_of", &d, || knuckle::series_of(d));
        s.call("Thread::new", &d, || Thread::new(d));
    }
    let all = knuckle::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 64, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::diameter", &t, || t.diameter());
        s.val("Thread::diameter_mm", &t, || t.diameter_mm());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::pitch_mm", &t, || t.pitch_mm());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::standing", &t, || t.standing());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.root_diameter_external, b.minor_diameter_internal],
                b.pitch_diameter,
                b.major,
                Some(b.major_diameter_internal),
            );
        }
        s.call("oracle::catalogue_dimensions", &t, || {
            oracle::catalogue_dimensions(t)
        });
        assert!(s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
            .is_empty());
        for c in Class::ALL {
            s.call("Thread::limits", &(t, c), || t.limits(c));
        }
    }
    s.finish();
}

#[test]
fn camera_filter() {
    use crate::threads::camera_filter::{self, Series, Thread};
    use crate::threads::metric;
    let mut s = Sweep::new("camera_filter");
    for &d in &numbers() {
        for &p in &numbers() {
            s.call("find", &(d, p), || camera_filter::find(d, p));
        }
    }
    for n in whole() {
        s.call("Thread::new", &(n, 50), || Thread::new(n, 50));
        s.call("Thread::new", &(5200, n), || Thread::new(5200, n));
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::threads", &series, || series.threads());
    }
    let all = s
        .val("all_threads", &"all", camera_filter::all_threads)
        .unwrap_or_default();
    for t in texts(&sample(&all, 10, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::diameter_hundredths", &t, || {
            t.diameter_hundredths()
        });
        s.val("Thread::pitch_hundredths", &t, || t.pitch_hundredths());
        s.val("Thread::diameter", &t, || t.diameter());
        s.val("Thread::pitch", &t, || t.pitch());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_external, b.minor_internal],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        let classes = s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default();
        for c in classes.into_iter().chain([metric::Class::ALL[0]]) {
            if let Some(Ok(cl)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &cl.limits);
            }
        }
    }
    s.finish();
}

#[test]
fn pg() {
    use crate::threads::pg::{self, oracle, Class, Series, Thread};
    let mut s = Sweep::new("pg");
    for &d in &numbers() {
        for &n in &numbers() {
            s.call("find", &(d, n), || pg::find(d, n));
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for n in (0..=u16::MAX).step_by(53).chain(0..=500) {
        s.call("Thread::new", &n, || Thread::new(n));
    }
    let all: Vec<Thread> = Series::ALL
        .iter()
        .flat_map(|series| {
            s.val("Series::threads", series, || series.threads())
                .unwrap_or_default()
        })
        .collect();
    for t in texts(&sample(&all, 10, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::number_tenths", &t, || t.number_tenths());
        s.val("Thread::number", &t, || t.number());
        s.val("Thread::diameter_tenths", &t, || t.diameter_tenths());
        s.val("Thread::diameter_mm", &t, || t.diameter_mm());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::pitch_mm", &t, || t.pitch_mm());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::standing", &t, || t.standing());
        s.call("Thread::depth_hundredths", &t, || t.depth_hundredths());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.basic(
                "Thread::basic",
                &t,
                [b.minor_diameter, b.minor_diameter],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        s.call("oracle::stored_pitch", &t, || oracle::stored_pitch(t));
        s.val("oracle::designation", &t, || oracle::designation(t));
        assert!(s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
            .is_empty());
        for c in Class::ALL {
            s.call("Thread::limits", &(t, c), || t.limits(c));
        }
    }
    s.finish();
}

#[test]
fn square() {
    use crate::threads::square::{self, oracle, Class, Series, Thread};
    let mut s = Sweep::new("square");
    for &d in &numbers() {
        for &p in &numbers() {
            s.call("find", &(d, p), || square::find(d, p));
        }
    }
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("oracle::series_id", &series, || oracle::series_id(series));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for d in (0..=u16::MAX).step_by(61).chain(0..=400) {
        s.call("Thread::new", &d, || Thread::new(d));
    }
    let all: Vec<Thread> = Series::ALL
        .iter()
        .flat_map(|series| {
            s.val("Series::threads", series, || series.threads())
                .unwrap_or_default()
        })
        .collect();
    for t in texts(&sample(&all, 40, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::diameter", &t, || t.diameter());
        s.val("Thread::diameter_mm", &t, || t.diameter_mm());
        s.val("Thread::pitch", &t, || t.pitch());
        s.val("Thread::pitch_mm", &t, || t.pitch_mm());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::usual_depth_mm", &t, || t.usual_depth_mm());
        s.val("Thread::standing", &t, || t.standing());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.positive("Thread::basic", &t, b.major);
            s.positive("Thread::basic", &t, b.pitch);
        }
        assert!(s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
            .is_empty());
        for c in Class::ALL {
            s.call("Thread::limits", &(t, c), || t.limits(c));
        }
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The pipe threads and the tap drills
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn pipe() {
    use crate::threads::pipe::american::{self, AngleOn, GaugePlane};
    use crate::threads::pipe::iso::{self, Turns};
    use crate::threads::pipe::{self, oracle, Class, Series, Size, Spelling, Thread};
    let mut s = Sweep::new("pipe");
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.val("Series::is_iso", &series, || series.is_iso());
        s.val("Series::is_taper", &series, || series.is_taper());
        s.val("Series::unit", &series, || series.unit());
        s.val("Series::sizes", &series, || series.sizes().len());
        s.val("Series::threads", &series, || series.threads().len());
        s.val("Series::classes", &series, || series.classes());
        s.val("american::sizes", &series, || american::sizes(series).len());
        s.val("iso::sizes", &series, || iso::sizes(series).len());
        s.val("oracle::ids", &series, || oracle::ids(series));
        s.call("oracle::catalogue_pitch_places", &series, || {
            oracle::catalogue_pitch_places(series)
        });
        s.val("oracle::limits_file", &series, || {
            oracle::limits_file(series)
        });
        for &h in &whole() {
            s.val("oracle::npt_note", &(series, h), || {
                oracle::npt_note(series, h)
            });
        }
        for &x in &numbers() {
            for &n in &numbers() {
                s.call("find", &(series, x, n), || pipe::find(series, x, n));
            }
        }
        for &u in &whole() {
            let size = Size::sixteenths(u);
            s.val("american::has", &(series, u), || {
                american::has(series, size)
            });
            s.val("iso::has", &(series, u), || iso::has(series, size));
            s.call("american::basic", &(series, u), || {
                american::basic(series, size)
            });
            s.call("iso::taper", &(series, u), || iso::taper(series, size));
            for side in SIDES {
                s.call("american::taper", &(series, u, side), || {
                    american::taper(series, size, side)
                });
            }
            for c in Class::ALL {
                let ctx = (series, u, c);
                if let Some(Ok(l)) = s.call("american::straight_limits", &ctx, || {
                    american::straight_limits(series, size, c)
                }) {
                    s.limits("american::straight_limits", &ctx, &l.limits);
                }
                let r = s.call("american::straight_limits_by_rule", &ctx, || {
                    american::straight_limits_by_rule(series, size, c)
                });
                if let Some(Ok(l)) = r {
                    s.limits("american::straight_limits_by_rule", &ctx, &l.limits);
                }
            }
            s.call("Thread::new", &(series, u), || Thread::new(series, size));
        }
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    for &u in &whole() {
        let size = Size::sixteenths(u);
        s.val("Size::sixteenths", &u, || size);
        s.val("Size::in_sixteenths", &u, || size.in_sixteenths());
        s.val("Size::inches", &u, || size.inches());
        s.val("Size::ratio", &u, || size.ratio());
        s.val("Size::label", &u, || size.label(Spelling::Spaced));
        s.call("american::npt_basic", &u, || american::npt_basic(size));
        s.call("american::tpi_halves", &u, || american::tpi_halves(size));
        s.val("american::tpi_label", &u, || american::tpi_label(u));
        s.call("american::npt_form", &u, || american::npt_form(u));
        s.call("american::nptf_form", &u, || american::nptf_form(u));
        s.val("iso::tpi", &u, || iso::tpi(size));
        if let Some(Ok(b)) = s.call("iso::basic", &u, || iso::basic(size)) {
            s.basic(
                "iso::basic",
                &u,
                [b.minor, b.minor],
                b.pitch_diameter,
                b.major,
                None,
            );
        }
        if let Some(Ok(l)) = s.call("iso::rp_limits", &u, || iso::rp_limits(size)) {
            s.limits("iso::rp_limits", &u, &l.limits);
        }
        s.call("iso::t2_turns", &u, || iso::t2_turns(size));
        for c in Class::ALL {
            if let Some(Ok(l)) = s.call("iso::g_limits", &(u, c), || iso::g_limits(size, c)) {
                s.limits("iso::g_limits", &(u, c), &l.limits);
            }
        }
    }
    for q in [0u8, 1, 3, 4, 5, 11, 255] {
        let t = s
            .val("iso::Turns::quarters", &q, || Turns::quarters(q))
            .unwrap();
        s.val("iso::Turns::in_quarters", &q, || t.in_quarters());
        s.val("iso::Turns::value", &q, || t.value());
        s.val("iso::Turns::label", &q, || t.label());
    }
    for &o in &few() {
        for &n in &few() {
            for &l in &few() {
                if let Some(Ok(b)) = s.call("american::taper_basic", &(o, n, l), || {
                    american::taper_basic(o, n, l)
                }) {
                    for x in [b.e0, b.e1, b.e2, b.l2] {
                        s.positive("american::taper_basic", &(o, n, l), x);
                    }
                }
            }
        }
    }
    for g in [GaugePlane::EndOfPipe, GaugePlane::EndOfFitting] {
        s.val("oracle::gauged_at", &g, || oracle::gauged_at(g));
    }
    let angles: Vec<AngleOn> = [16u32, 28, 54]
        .iter()
        .filter_map(|&h| american::npt_form(h).ok().map(|f| f.angle_on))
        .collect();
    for a in angles.into_iter().chain(
        [16u32, 54]
            .iter()
            .filter_map(|&h| american::nptf_form(h).ok().map(|f| f.angle_on)),
    ) {
        s.val("oracle::angle_on", &a, || oracle::angle_on(a));
    }
    s.val("oracle::r_note", &(), oracle::r_note);
    s.val("oracle::rc_note", &(), oracle::rc_note);
    let all = pipe::all_threads();
    s.val("all_threads", &(), || all.len());
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Size::parse", &l, || Size::parse(&t));
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::size", &t, || t.size());
        s.val("Thread::tpi", &t, || t.tpi());
        s.val("Thread::designation", &t, || t.designation());
        s.call("Thread::basic", &t, || t.basic());
        s.val("oracle::designation", &t, || oracle::designation(t));
        s.call("oracle::stored_pitch_mm", &t, || oracle::stored_pitch_mm(t));
        s.val("Thread::classes", &t, || t.classes());
        for c in Class::ALL {
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
            }
            s.call("Thread::taper", &(t, c), || t.taper(c));
        }
    }
    s.finish();
}

#[test]
fn tap_drills() {
    use crate::threads::tap_drills::{self, oracle, Class, Editions, Of, Series, Thread};
    use crate::threads::{metric, pipe, unified};
    let mut s = Sweep::new("tap_drills");
    for &d in &numbers() {
        for &p in &numbers() {
            for series in Series::ALL {
                s.call("find", &(series, d, p), || tap_drills::find(series, d, p));
            }
            s.call("iso_metric_drill", &(d, p), || {
                tap_drills::iso_metric_drill(d, p)
            });
        }
        s.call("probable_oversize", &d, || tap_drills::probable_oversize(d));
        s.call("probable_hole", &d, || tap_drills::probable_hole(d));
    }
    for &a in &few() {
        for &b in &few() {
            for &c in &few() {
                s.call("percent_of_thread", &(a, b, c), || {
                    tap_drills::percent_of_thread(a, b, c)
                });
            }
        }
    }
    for e in [Editions::Both, Editions::Only1969, Editions::Only1991] {
        s.val("Editions::in_1969", &e, || e.in_1969());
        s.val("Editions::in_1991", &e, || e.in_1991());
        s.val("oracle::read_in", &e, || oracle::read_in(e));
    }
    for c in Class::ALL {
        s.val("Class::name", &c, || c.name());
        s.val("Class::side", &c, || c.side());
    }
    let others: Vec<Of> = metric::all_threads()
        .into_iter()
        .step_by(7)
        .map(Of::Metric)
        .chain(
            unified::all_threads()
                .into_iter()
                .step_by(5)
                .map(Of::Unified),
        )
        .chain(pipe::all_threads().into_iter().map(Of::Pipe))
        .collect();
    let mut all = Vec::new();
    for series in Series::ALL {
        s.val("Series::name", &series, || series.name());
        s.call("Series::iso_table", &series, || series.iso_table());
        s.val("Series::unit", &series, || series.unit());
        s.val("oracle::thread_system", &series, || {
            oracle::thread_system(series)
        });
        all.extend(
            s.val("Series::threads", &series, || series.threads())
                .unwrap_or_default(),
        );
        for &of in &others {
            s.call("Thread::new", &(series, of), || Thread::new(series, of));
        }
    }
    for t in texts(&sample(&all, 60, |t| t.designation())) {
        let l = label(&t);
        s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        });
        s.call("Series::from_name", &l, || Series::from_name(&t));
        s.call("Class::from_name", &l, || Class::from_name(&t));
        s.call("oracle::catalogue_drill", &l, || {
            oracle::catalogue_drill("ISO metric coarse", &t)
        });
        s.call("oracle::catalogue_drill", &l, || {
            oracle::catalogue_drill(&t, "M8")
        });
    }
    for t in all {
        s.val("Thread::series", &t, || t.series());
        s.val("Thread::of", &t, || t.of());
        s.val("Thread::designation", &t, || t.designation());
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            s.positive("Thread::basic", &t, b.major);
            s.positive("Thread::basic", &t, b.pitch);
        }
        s.val("oracle::iso_designation", &t, || oracle::iso_designation(t));
        if let Of::Unified(u) = t.of() {
            s.call("oracle::thread_label", &t, || oracle::thread_label(u));
            s.val("oracle::series_label", &t, || oracle::series_label(u));
        }
        for c in Class::ALL {
            for d in s
                .call("Thread::drills", &(t, c), || t.drills(c))
                .and_then(Result::ok)
                .unwrap_or_default()
            {
                s.positive("Thread::drills", &(t, c), d.diameter);
            }
            for d in s
                .call("Thread::drills_by_rule", &(t, c), || t.drills_by_rule(c))
                .and_then(Result::ok)
                .unwrap_or_default()
            {
                s.positive("Thread::drills_by_rule", &(t, c), d.diameter);
            }
        }
        s.val("Thread::classes", &t, || t.classes());
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// The front door
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalogue() {
    use crate::threads::catalogue::{
        self, oracle, Family, FitRule, Group, Item, Pitch, Profile, SeriesFamily, Unit,
    };
    use crate::threads::oracle::{catalogue_row, fill_catalogue_row, Cell, Row};
    let mut s = Sweep::new("catalogue");
    s.val("pipe_taper", &(), catalogue::pipe_taper);
    for p in [
        Profile::V,
        Profile::RoundedV,
        Profile::Trapezoidal,
        Profile::Buttress,
        Profile::Round,
    ] {
        s.val("Profile::name", &p, || p.name());
    }
    for u in [Unit::Inch, Unit::Millimetre] {
        s.val("Unit::symbol", &u, || u.symbol());
    }
    for g in Group::ALL {
        s.val("Group::name", &g, || g.name());
        s.val("Group::items", &g, || g.items());
    }
    for f in Family::ALL {
        s.val("Family::name", &f, || f.name());
        s.val("Family::items", &f, || f.items());
    }
    // Item::find walks every thread of the item, so its pairs run over fewer numbers.
    for item in Item::ALL {
        s.val("Item::name", &item, || item.name());
        s.val("Item::group", &item, || item.group());
        s.val("Item::family", &item, || item.family());
        s.val("Item::counts_tpi", &item, || item.counts_tpi());
        if let Some(form) = s.val("Item::form", &item, || item.form()) {
            s.call("Form::included_angle", &item, || form.included_angle());
        }
        s.val("Item::threads", &item, || item.threads().len());
        for &d in &few() {
            for &p in &few() {
                s.call("Item::find", &(item, d, p), || {
                    item.find(d, Pitch::Length(p))
                });
                s.call("Item::find", &(item, d, p), || item.find(d, Pitch::Tpi(p)));
            }
        }
        // A series' facts, its sizes by their numbers and the size a face takes: each walks the item's threads,
        // so the numbers are fewer still.
        s.val("Item::series_family", &item, || item.series_family());
        s.val("Item::unit", &item, || item.unit());
        s.val("Item::sides", &item, || item.sides());
        s.val("Item::off_list_sizes", &item, || item.off_list_sizes());
        s.val("Item::tip", &item, || item.tip());
        s.call("Item::largest_major", &item, || item.largest_major());
        // Each works out every listed size's classes: one side each.
        s.val("Item::threads_on", &item, || {
            item.threads_on(Side::Internal).len()
        });
        s.val("Item::designations_on", &item, || {
            item.designations_on(Side::External).len()
        });
        for &d in &[f64::NAN, 0.0, 8.0, 1e5, f64::MAX] {
            s.call("Item::sizes_at", &(item, d), || {
                item.sizes_at(d).first().copied()
            });
            for &p in &[f64::NAN, 1e-9, 1.25, 25.4 / 21.0] {
                s.call("Item::size_of", &(item, d, p), || item.size_of(d, p));
                s.call("Item::write_size", &(item, d, p), || item.write_size(d, p));
            }
        }
        // A diameter that is no length is refused at once on every side and rule; a length walks the item's sizes
        // (and past its largest, its family's), so it is tried once a side.
        for &d in &[f64::NAN, 0.0, f64::INFINITY] {
            for side in SIDES {
                for rule in [FitRule::Nominal, FitRule::DrillOnly] {
                    s.call("Item::fit", &(item, d, side, rule), || {
                        item.fit(d, side, rule)
                    });
                }
            }
        }
        for &d in &[8.0, 1e5] {
            for (side, rule) in [
                (Side::External, FitRule::Nominal),
                (Side::Internal, FitRule::DrillOnly),
            ] {
                s.call("Item::fit", &(item, d, side, rule), || {
                    item.fit(d, side, rule)
                });
            }
        }
    }
    for family in [SeriesFamily::IsoMetric, SeriesFamily::Unified] {
        s.val("SeriesFamily::items", &family, || family.items());
    }
    let all = s.val("all", &(), catalogue::all).unwrap();
    let mut names = sample(&all, 120, |t| t.designation());
    names.extend(Item::ALL.iter().map(|i| i.name().to_string()));
    names.extend(Group::ALL.iter().map(|g| g.name().to_string()));
    for t in texts(&names) {
        let l = label(&t);
        s.call("find", &l, || catalogue::find(&t));
        s.call("read", &l, || catalogue::read(&t));
        s.call("read_as_written", &l, || catalogue::read_as_written(&t));
        s.call("Item::from_name", &l, || Item::from_name(&t));
        s.call("Group::from_name", &l, || Group::from_name(&t));
        s.val("oracle::readings_of", &l, || oracle::readings_of(&t).len());
        let mut row = s
            .echo("crate::threads::oracle::Row::new", &l, || {
                Row::new(t.clone())
            })
            .unwrap();
        s.echo("crate::threads::oracle::Row::push", &l, || {
            row.push("designation", Cell::text(t.clone()));
        });
        s.echo("crate::threads::oracle::Cell::text", &l, || {
            Cell::text(t.clone())
        });
        s.echo("crate::threads::oracle::Row::get", &l, || {
            row.get(&t).cloned()
        });
        s.echo("oracle::designation_of", &l, || {
            oracle::designation_of(&row)
        });
    }
    for &x in &numbers() {
        s.echo("crate::threads::oracle::Cell::number", &x, || {
            Cell::number(Some(x))
        });
        let made = s.echo("crate::threads::oracle::catalogue_row", &x, || {
            catalogue_row(format!("{x}"), vec![("pitch_mm", Cell::number(Some(x)))])
        });
        let mut row = made.unwrap();
        s.echo("crate::threads::oracle::fill_catalogue_row", &x, || {
            fill_catalogue_row(&mut row, &["tpi", "designation"]);
        });
    }
    // The threads `read` gives off the catalogue's lists (sizes by their family's rule, Rc and Rp, an inch buttress
    // size off the preferred series, custom threads), from the tools' spellings with one character removed or
    // doubled: each goes through every method below with the catalogue's own.
    let spellings = [
        "M7x0.9",
        "MJ7x0.9",
        "M16xPh3P1.5-LH",
        "M8x1-6g",
        "1/4-21 UNS",
        "#1-80 UN-2A",
        "0.3-30 UNS",
        "Tr 25x5",
        "Tr25x10(P5)",
        "S25x5",
        "1 1/4-6 ACME",
        "1.3-6 STUB ACME",
        "1-7 BUTT",
        "3/4-20 BUTT-2A",
        "Rc 1/2",
        "RP3/4",
        "G1/2A",
        "1/2-14NPT",
        "Custom 10x1.5x60",
        "Custom 20x3x29.5",
        "Custom Tr20x2.5",
        "Custom Acme25.4x5.08",
        "Custom S21x2.5",
        "Custom Butt30x2.5",
        "Custom Square17x3",
    ]
    .map(str::to_string);
    let mut off_list: Vec<catalogue::Thread> = Vec::new();
    for t in texts(&spellings) {
        let l = label(&t);
        if let Some(Ok(r)) = s.call("read", &l, || catalogue::read(&t)) {
            if !r.thread.is_listed() && !off_list.contains(&r.thread) {
                off_list.push(r.thread);
            }
        }
    }
    // Hostile classes for a thread's full spelling, which holds the class it is given.
    let classes = texts(&[]);
    for (n, t) in all.into_iter().chain(off_list).enumerate() {
        // Every 40th thread also takes every hostile class, hostile radii for its grooves and its external classes
        // for a tapped hole.
        let sampled = n % 40 == 0;
        s.val("Thread::is_listed", &t, || t.is_listed());
        if let Some(Ok(d)) = s.call("Thread::default_tap_drill", &t, || t.default_tap_drill()) {
            s.positive("Thread::default_tap_drill", &t, d);
        }
        if let Some(Ok(d)) = s.call("Thread::default_drill", &t, || t.default_drill()) {
            s.positive("Thread::default_drill", &t, d.diameter_mm);
        }
        if let Some(Ok((lo, hi))) =
            s.call("Thread::tap_drill_range", &t, || t.tap_drill_range(None))
        {
            s.positive("Thread::tap_drill_range", &t, lo);
            if lo.partial_cmp(&hi).is_none_or(std::cmp::Ordering::is_gt) {
                s.problem(format!("RANGE Thread::tap_drill_range {t}: {lo} {hi}"));
            }
        }
        s.val("Thread::nominal", &t, || t.nominal());
        for (class, hand) in [(None, false), (Some("6g"), true)] {
            s.call("Thread::spelled", &(t, class), || t.spelled(class, hand));
        }
        for text in classes.iter().step_by(if sampled { 1 } else { 1000 }) {
            s.echo("Thread::spelled", &(t, label(text)), || {
                t.spelled(Some(text), true)
            });
        }
        for side in SIDES {
            s.val("Thread::takes_side", &(t, side), || t.takes_side(side));
            if let Some(Ok((inner, outer))) = s.call("Thread::span", &(t, side), || t.span(side)) {
                s.positive("Thread::span", &(t, side), inner);
                s.positive("Thread::span", &(t, side), outer - inner);
                for d in [2.0 * inner, 2.0 * outer, f64::NAN, -1.0] {
                    s.call("Thread::fits", &(t, side, d), || t.fits(side, d));
                }
            }
            if let Some(Ok(g)) = s.call("Thread::groove", &(t, side), || t.groove(side)) {
                s.positive("Thread::groove", &(t, side), g.crest_r);
                s.positive("Thread::groove", &(t, side), g.root_r);
                s.positive("Thread::groove", &(t, side), g.crest_flat);
                s.positive("Thread::groove", &(t, side), g.basic_depth);
                let ctx = (t, side);
                s.call("Thread::fits", &ctx, || t.fits(side, 2.0 * g.crest_r));
                for (key, made) in [
                    (
                        "Groove::major_r",
                        s.val("Groove::major_r", &ctx, || g.major_r()),
                    ),
                    (
                        "Groove::start_major",
                        s.val("Groove::start_major", &ctx, || g.start_major()),
                    ),
                    ("Groove::reach", s.val("Groove::reach", &ctx, || g.reach())),
                ] {
                    if let Some(x) = made {
                        s.positive(key, &ctx, x);
                    }
                }
                s.val("Groove::width", &ctx, || g.width(g.root_r));
                s.val("Groove::extents", &ctx, || g.extents(g.crest_r));
                s.val("Groove::at_major", &ctx, || {
                    g.at_major(2.0 * g.major_r() + 1.0)
                });
                if let Some((points, wide)) =
                    s.val("Groove::section", &ctx, || g.section(g.crest_r))
                {
                    s.positive("Groove::section", &ctx, wide);
                    if points.len() != 4 {
                        s.problem(format!("SECTION {t} {side}: {points:?}"));
                    }
                }
                for r in few().into_iter().filter(|_| sampled) {
                    s.echo("Groove::width", &(t, side, r), || g.width(r));
                    s.echo("Groove::extents", &(t, side, r), || g.extents(r));
                    s.echo("Groove::at_major", &(t, side, r), || g.at_major(r));
                    s.echo("Groove::section", &(t, side, r), || g.section(r));
                }
            }
            if let Some(Ok(g)) = s.call("Thread::modelled_groove", &(t, side), || {
                t.modelled_groove(side, None)
            }) {
                s.positive("Thread::modelled_groove", &(t, side), g.crest_flat);
            }
            if let Some(Ok(d)) = s.call("Thread::modelled_crest_diameter", &(t, side), || {
                t.modelled_crest_diameter(side, None)
            }) {
                s.positive("Thread::modelled_crest_diameter", &(t, side), d);
            }
        }
        s.val("Thread::family_thread", &t, || t.family_thread());
        s.val("FamilyThread::family", &t, || t.family_thread().family());
        s.val("Thread::family", &t, || t.family());
        s.val("Thread::item", &t, || t.item());
        s.val("Thread::group", &t, || t.group());
        s.val("Thread::designation", &t, || t.designation());
        s.val("Thread::unit", &t, || t.unit());
        s.val("Thread::form", &t, || t.form());
        s.val("Thread::standing", &t, || t.standing());
        if let Some(Ok(d)) = s.call("Thread::dimensions", &t, || t.dimensions()) {
            s.positive("Thread::dimensions", &t, d.major);
            s.positive("Thread::dimensions", &t, d.pitch);
            s.val("Dimensions::to_mm", &t, || d.to_mm());
        }
        s.call("Thread::dimensions_mm", &t, || t.dimensions_mm());
        s.call("Thread::tap_drill", &t, || t.tap_drill());
        for c in s
            .val("Thread::classes", &t, || t.classes())
            .unwrap_or_default()
        {
            s.val("Class::name", &c, || c.name());
            s.val("Class::side", &c, || c.side());
            if let Some(Ok(l)) = s.call("Thread::limits", &(t, c), || t.limits(c)) {
                s.limits("Thread::limits", &(t, c), &l.limits);
                s.limits("Thread::limits", &(t, c), &l.limits_mm);
            }
            s.call("Thread::taper", &(t, c), || t.taper(c));
            // A modelled thread in the class, on its side and on the other, which refuses it.
            for side in SIDES {
                let ctx = (t, c, side);
                if let Some(Ok(g)) = s.call("Thread::modelled_groove", &ctx, || {
                    t.modelled_groove(side, Some(&c))
                }) {
                    s.positive("Thread::modelled_groove", &ctx, g.crest_r);
                    s.positive("Thread::modelled_groove", &ctx, g.root_r);
                    s.positive("Thread::modelled_groove", &ctx, g.crest_flat);
                    s.positive("Thread::modelled_groove", &ctx, g.basic_depth);
                }
            }
            let ctx = (t, c);
            if let Some(Ok(d)) = s.call("Thread::modelled_crest_diameter", &ctx, || {
                t.modelled_crest_diameter(c.side(), Some(&c))
            }) {
                s.positive("Thread::modelled_crest_diameter", &ctx, d);
            }
            // The drills a tapped hole accepts in the class: an internal class's, refused for an external one.
            if c.side() == Side::Internal || sampled {
                s.call("Thread::tap_drill_range", &ctx, || {
                    t.tap_drill_range(Some(&c))
                });
            }
        }
    }
    // A face outside a thread's span: the size its series takes there decides, which walks the series' sizes, so a
    // few threads of small series take it.
    for text in [
        "M8",
        "1/4-20 UNC",
        "R 1/2",
        "Rc 1/2",
        "Tr 40x7",
        "Rd 40 x 1/6",
        "1/2 NPT",
        "Custom 10x1.5x60",
    ] {
        let t = catalogue::find(text).unwrap();
        for side in SIDES {
            for d in [1e-9, 0.5, 13.0, 1e9] {
                s.call("Thread::fits", &(t, side, d), || t.fits(side, d));
            }
        }
    }
    // A groove of hostile numbers: no panic, whatever the numbers.
    for &x in &few() {
        let g = catalogue::Groove {
            flank_lo: x,
            flank_hi: -x,
            crest_r: x,
            crest_flat: x,
            root_r: 1.0,
            basic_depth: x,
            internal: x > 1.0,
            taper: Some(x),
            gauge_length: Some(x),
            thread_length: None,
            pitch: x,
        };
        for &r in &few() {
            s.echo("Groove::width", &(x, r), || g.width(r));
            s.echo("Groove::extents", &(x, r), || g.extents(r));
            s.echo("Groove::at_major", &(x, r), || g.at_major(r));
            s.echo("Groove::section", &(x, r), || g.section(r));
            let parallel = catalogue::Groove { taper: None, ..g };
            s.echo("Groove::section", &(x, r), || parallel.section(r));
        }
        s.echo("Groove::major_r", &x, || g.major_r());
        s.echo("Groove::start_major", &x, || g.start_major());
        s.echo("Groove::reach", &x, || g.reach());
    }
    s.finish();
}

// ---------------------------------------------------------------------------------------------------------------
// Custom threads
// ---------------------------------------------------------------------------------------------------------------

/// Every profile (hostile angles among the V's) at every pair of hostile numbers, the exact constructor over
/// hostile whole numbers of nanometres, the readers over hostile text and the custom designations with a
/// character removed or doubled, and every method of every thread they read, whose designation must read back.
#[test]
fn custom() {
    use crate::threads::custom::{self, Profile, Thread};
    let mut s = Sweep::new("custom");
    let mut profiles = vec![
        Profile::Trapezoidal,
        Profile::Acme,
        Profile::MetricButtress,
        Profile::InchButtress,
        Profile::Square,
        Profile::V(20_000_000),
        Profile::V(60_000_000),
        Profile::V(90_000_000),
    ];
    profiles.extend(whole().into_iter().map(Profile::V));
    for &p in &profiles {
        s.val("Profile::token", &p, || p.token());
        s.val("Profile::flanks", &p, || p.flanks());
        for &d in &numbers() {
            for &q in &numbers() {
                let ctx = (p, d, q);
                if let Some(Ok(b)) = s.call("basic", &ctx, || custom::basic(p, d, q)) {
                    let internal = (b.major_internal > b.major).then_some(b.major_internal);
                    let minors = [b.minor_external, b.minor_internal];
                    s.basic("basic", &ctx, minors, b.pitch_diameter, b.major, internal);
                    s.positive("basic", &ctx, b.thread_height);
                }
            }
        }
    }
    let lengths: Vec<u64> = HOSTILE_U64
        .iter()
        .copied()
        .chain([
            1_500_000,
            2_540_000,
            10_000_000,
            10_000_000_000,
            10_000_000_001,
        ])
        .collect();
    for &p in &profiles {
        for &d in &lengths {
            for &q in &lengths {
                s.call("Thread::new", &(p, d, q), || Thread::new(p, d, q));
            }
        }
        // The thread of a profile at numbers in millimetres, held to six decimals.
        for &d in &few() {
            for &q in &few() {
                let ctx = (p, d, q);
                if let Some(Ok(t)) = s.call("Thread::of_mm", &ctx, || Thread::of_mm(p, d, q)) {
                    if Thread::from_designation(&t.designation()) != Ok(t) {
                        s.problem(format!("NO ROUND TRIP {t:?} of {ctx:?}"));
                    }
                }
            }
        }
    }
    // A V of any angle in degrees, and an angle held in millionths of a degree.
    for &a in &numbers() {
        if let Some(Ok(v)) = s.call("Profile::v", &a, || Profile::v(a)) {
            if !matches!(v, Profile::V(_)) {
                s.problem(format!("NOT A V {a}: {v:?}"));
            }
        }
    }
    for m in whole() {
        s.val("degrees", &m, || custom::degrees(m));
    }
    let examples = [
        "Custom 10x1.5x60",
        "Custom 20x3x29.5",
        "Custom 12.7x1.5875x47.5",
        "Custom Tr20x2.5",
        "Custom Acme25.4x5.08",
        "Custom S21x2.5",
        "Custom Butt30x2.5",
        "Custom Square17x3",
    ]
    .map(str::to_string);
    let mut read: Vec<Thread> = Vec::new();
    for t in texts(&examples) {
        let l = label(&t);
        if let Some(Ok(thread)) = s.call("Thread::from_designation", &l, || {
            Thread::from_designation(&t)
        }) {
            if !read.contains(&thread) {
                read.push(thread);
            }
        }
        s.call("Profile::from_token", &l, || Profile::from_token(&t));
    }
    assert!(read.len() >= examples.len(), "{read:?}");
    for t in read {
        s.val("Thread::profile", &t, || t.profile());
        s.val("Thread::major_mm", &t, || t.major_mm());
        s.val("Thread::pitch_mm", &t, || t.pitch_mm());
        if let Some(text) = s.val("Thread::designation", &t, || t.designation()) {
            if Thread::from_designation(&text) != Ok(t) {
                s.problem(format!("NO ROUND TRIP {t:?}: {text}"));
            }
        }
        if let Some(Ok(b)) = s.call("Thread::basic", &t, || t.basic()) {
            let internal = (b.major_internal > b.major).then_some(b.major_internal);
            let minors = [b.minor_external, b.minor_internal];
            s.basic(
                "Thread::basic",
                &t,
                minors,
                b.pitch_diameter,
                b.major,
                internal,
            );
        }
    }
    s.finish();
}
