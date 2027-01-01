//! Opt-in log of the construction paths an operation tries (feature `attempts`, off by default).
//!
//! Not upstream. An operation that tries one way of building a result and, when it fails, goes
//! on to another (a fillet's exact build before its traced sessions, the Auto-to-Mitre turn
//! ladder, the overflow retries, a chamfer's past-rim fill) marks each try with [`begin`] and
//! closes it with its outcome. With the feature on, every try is recorded: its path name, the
//! try that encloses it, how long it took, whether it built and, when it did not, why. With the
//! feature off, [`Attempt`] is an empty value and every function here compiles to nothing.
//!
//! The log only observes: nothing reads it back into an operation. It is process-wide (the
//! tries of one operation can run in several crates, above and below the kernel's own calls);
//! each thread keeps its own stack of open tries, so nesting is per thread. [`take_jsonl`]
//! returns the records as JSON Lines and starts afresh. Times come from `std::time::Instant`,
//! never on `wasm32` (where `Instant::now` panics): there the records carry no times.
//!
//! # Record format (one JSON object per line)
//!
//! ```text
//! {"id":4,"parent":2,"depth":1,"path":"ops.blend.auto_to_mitre","ms":41.2,"outcome":"failed",
//!  "reason":"TooLarge { .. }","notes":{"cutoff":"1"}}
//! ```
//!
//! `outcome` is `built` (the try gave the result), `failed` (it gave an error, `reason` its
//! debug form), `none` (it found nothing to build; `reason` says why when the caller knows) or
//! `dropped` (it was never closed: a panic or an early return past it).

/// One open try of a construction path. Close it with [`Attempt::built`], [`Attempt::failed`],
/// [`Attempt::none`] or [`Attempt::end`]; dropped open, it records `dropped`.
#[derive(Debug)]
#[must_use = "an attempt records its outcome when it is closed"]
pub struct Attempt {
    #[cfg(feature = "attempts")]
    open: Option<enabled::Open>,
}

/// Opens a try of the path `path` (by convention `<crate>.<operation>.<path>`, e.g.
/// `"ops.blend.exact_round"`), nested in the thread's innermost open try.
#[inline]
pub fn begin(path: &'static str) -> Attempt {
    #[cfg(feature = "attempts")]
    {
        Attempt {
            open: Some(enabled::open(path)),
        }
    }
    #[cfg(not(feature = "attempts"))]
    {
        let _ = path;
        Attempt {}
    }
}

/// Whether tries are recorded (the `attempts` feature is on). A caller that would compute
/// something only to note it asks this first.
#[inline]
#[must_use]
pub const fn enabled() -> bool {
    cfg!(feature = "attempts")
}

impl Attempt {
    /// Notes `key = value` on the try (a parameter of the path, a feature of the geometry).
    #[inline]
    pub fn note<V: core::fmt::Display + ?Sized>(&mut self, key: &'static str, value: &V) {
        #[cfg(feature = "attempts")]
        if let Some(o) = self.open.as_mut() {
            o.notes.push((key, value.to_string()));
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (self, key, value);
    }

    /// The try built its result.
    #[inline]
    pub fn built(mut self) {
        #[cfg(feature = "attempts")]
        if let Some(o) = self.open.take() {
            enabled::close(o, "built", None);
        }
        #[cfg(not(feature = "attempts"))]
        let _ = &mut self;
    }

    /// The try failed with `reason`.
    #[inline]
    pub fn failed<E: core::fmt::Debug + ?Sized>(mut self, reason: &E) {
        #[cfg(feature = "attempts")]
        if let Some(o) = self.open.take() {
            enabled::close(o, "failed", Some(format!("{reason:?}")));
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (&mut self, reason);
    }

    /// The try found nothing to build, for `why`.
    #[inline]
    pub fn none(mut self, why: &str) {
        #[cfg(feature = "attempts")]
        if let Some(o) = self.open.take() {
            enabled::close(o, "none", (!why.is_empty()).then(|| why.to_owned()));
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (&mut self, why);
    }

    /// Closes the try by `r`: `built` on `Ok`, `failed` with the error on `Err`.
    #[inline]
    pub fn end<T, E: core::fmt::Debug>(self, r: &Result<T, E>) {
        #[cfg(feature = "attempts")]
        match r {
            Ok(_) => self.built(),
            Err(e) => self.failed(e),
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (self, r);
    }

    /// Closes the try by `r`: `built` on `Ok(Some)`, `none` on `Ok(None)`, `failed` on `Err`.
    #[inline]
    pub fn end_opt<T, E: core::fmt::Debug>(self, r: &Result<Option<T>, E>) {
        #[cfg(feature = "attempts")]
        match r {
            Ok(Some(_)) => self.built(),
            Ok(None) => self.none(""),
            Err(e) => self.failed(e),
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (self, r);
    }

    /// Closes the try by `r`, an outcome inside a fault: `built` on `Ok(Ok)`, `failed` with the
    /// refusal or the fault otherwise.
    #[inline]
    pub fn end_nested<T, R: core::fmt::Debug, E: core::fmt::Debug>(
        self,
        r: &Result<Result<T, R>, E>,
    ) {
        #[cfg(feature = "attempts")]
        match r {
            Ok(Ok(_)) => self.built(),
            Ok(Err(refused)) => self.failed(refused),
            Err(e) => self.failed(e),
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (self, r);
    }

    /// Closes the try by `r`: `built` on `Some`, `none` on `None`.
    #[inline]
    pub fn end_some<T>(self, r: &Option<T>) {
        #[cfg(feature = "attempts")]
        match r {
            Some(_) => self.built(),
            None => self.none(""),
        }
        #[cfg(not(feature = "attempts"))]
        let _ = (self, r);
    }
}

#[cfg(feature = "attempts")]
impl Drop for Attempt {
    fn drop(&mut self) {
        if let Some(o) = self.open.take() {
            enabled::close(o, "dropped", None);
        }
    }
}

/// `f`, recorded as a try of `path`: `built` on `Ok`, `failed` on `Err`.
#[inline]
pub fn run<T, E: core::fmt::Debug>(
    path: &'static str,
    f: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let a = begin(path);
    let r = f();
    a.end(&r);
    r
}

/// `f`, recorded as a try of `path`: `built` on `Ok(Some)`, `none` on `Ok(None)`, `failed` on
/// `Err`.
#[inline]
pub fn run_opt<T, E: core::fmt::Debug>(
    path: &'static str,
    f: impl FnOnce() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    let a = begin(path);
    let r = f();
    a.end_opt(&r);
    r
}

/// `f`, recorded as a try of `path`: `built` on `Some`, `none` on `None`.
#[inline]
pub fn run_some<T>(path: &'static str, f: impl FnOnce() -> Option<T>) -> Option<T> {
    let a = begin(path);
    let r = f();
    a.end_some(&r);
    r
}

/// `f`, recorded as a try of `path` by [`Attempt::end_nested`].
#[inline]
pub fn run_nested<T, R: core::fmt::Debug, E: core::fmt::Debug>(
    path: &'static str,
    f: impl FnOnce() -> Result<Result<T, R>, E>,
) -> Result<Result<T, R>, E> {
    let a = begin(path);
    let r = f();
    a.end_nested(&r);
    r
}

/// The tries recorded since the last call, as JSON Lines (empty without the feature), and a
/// fresh log.
#[must_use]
pub fn take_jsonl() -> String {
    #[cfg(feature = "attempts")]
    {
        enabled::take_jsonl()
    }
    #[cfg(not(feature = "attempts"))]
    {
        String::new()
    }
}

#[cfg(feature = "attempts")]
mod enabled {
    use core::fmt::Write as _;
    use std::cell::RefCell;
    use std::sync::{Mutex, PoisonError};

    #[derive(Debug)]
    pub(super) struct Open {
        id: u64,
        parent: Option<u64>,
        depth: usize,
        path: &'static str,
        #[cfg(not(target_arch = "wasm32"))]
        start: std::time::Instant,
        pub(super) notes: Vec<(&'static str, String)>,
    }

    struct Record {
        id: u64,
        parent: Option<u64>,
        depth: usize,
        path: &'static str,
        ms: Option<f64>,
        outcome: &'static str,
        reason: Option<String>,
        notes: Vec<(&'static str, String)>,
    }

    struct Log {
        next: u64,
        records: Vec<Record>,
    }

    static LOG: Mutex<Log> = Mutex::new(Log {
        next: 0,
        records: Vec::new(),
    });

    thread_local! {
        static STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn open(path: &'static str) -> Open {
        let id = {
            let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
            log.next += 1;
            log.next
        };
        let (parent, depth) = STACK.with(|s| {
            let mut s = s.borrow_mut();
            let p = s.last().copied();
            let d = s.len();
            s.push(id);
            (p, d)
        });
        Open {
            id,
            parent,
            depth,
            path,
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
            notes: Vec::new(),
        }
    }

    pub(super) fn close(o: Open, outcome: &'static str, reason: Option<String>) {
        #[cfg(not(target_arch = "wasm32"))]
        let ms = Some(o.start.elapsed().as_secs_f64() * 1000.0);
        #[cfg(target_arch = "wasm32")]
        let ms = None;
        STACK.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(at) = s.iter().rposition(|&i| i == o.id) {
                s.truncate(at);
            }
        });
        let reason = reason.map(|r| {
            let mut r = r.replace('\n', " ");
            if r.len() > 400 {
                let mut cut = 400;
                while !r.is_char_boundary(cut) {
                    cut -= 1;
                }
                r.truncate(cut);
            }
            r
        });
        let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
        log.records.push(Record {
            id: o.id,
            parent: o.parent,
            depth: o.depth,
            path: o.path,
            ms,
            outcome,
            reason,
            notes: o.notes,
        });
    }

    fn quote(out: &mut String, s: &str) {
        out.push('"');
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c if (c as u32) < 0x20 => {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    pub(super) fn take_jsonl() -> String {
        let records = {
            let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
            core::mem::take(&mut log.records)
        };
        let mut out = String::new();
        for r in records {
            let _ = write!(out, "{{\"id\":{},\"parent\":", r.id);
            match r.parent {
                Some(p) => {
                    let _ = write!(out, "{p}");
                }
                None => out.push_str("null"),
            }
            let _ = write!(out, ",\"depth\":{},\"path\":", r.depth);
            quote(&mut out, r.path);
            if let Some(ms) = r.ms {
                let _ = write!(out, ",\"ms\":{ms:.3}");
            }
            out.push_str(",\"outcome\":");
            quote(&mut out, r.outcome);
            if let Some(reason) = &r.reason {
                out.push_str(",\"reason\":");
                quote(&mut out, reason);
            }
            if !r.notes.is_empty() {
                out.push_str(",\"notes\":{");
                for (i, (k, v)) in r.notes.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    quote(&mut out, k);
                    out.push(':');
                    quote(&mut out, v);
                }
                out.push('}');
            }
            out.push_str("}\n");
        }
        out
    }
}

#[cfg(all(test, feature = "attempts"))]
mod tests {
    use super::*;

    #[test]
    fn nested_tries_record_their_parent_and_outcome() {
        let _ = take_jsonl();
        let outer = begin("t.outer");
        let mut inner = begin("t.inner");
        inner.note("k", &3);
        inner.failed(&"no room");
        outer.built();
        let log = take_jsonl();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{log}");
        assert!(
            lines[0].contains("\"path\":\"t.inner\"") && lines[0].contains("\"depth\":1"),
            "{log}"
        );
        assert!(
            lines[0].contains("\"outcome\":\"failed\"") && lines[0].contains("\\\"no room\\\""),
            "{log}"
        );
        assert!(lines[0].contains("\"notes\":{\"k\":\"3\"}"), "{log}");
        assert!(
            lines[1].contains("\"path\":\"t.outer\"") && lines[1].contains("\"parent\":null"),
            "{log}"
        );
    }
}
