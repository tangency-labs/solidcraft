//! Temporary probe for solidcraft#38168: what the kernel decided on the way, printed only in a
//! process started with `PROBE38168B` set. To be taken out again.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::kernel::Kernel;
use crate::topology::{edge, Brep};

/// The lines one process prints at most: of the way there, of the errors themselves, and of the
/// chamfer's own edges.
const CAPS: [usize; 3] = [32, 18, 240];

static SAID: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
/// The failures built since the last [`flush`], each place once: where, how often, the last text,
/// and the count of all failures when it was last built.
static BUILT: Mutex<Vec<(String, usize, String, usize)>> = Mutex::new(Vec::new());
static ALL: AtomicUsize = AtomicUsize::new(0);

/// Whether this process prints.
#[must_use]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PROBE38168B").is_some())
}

/// Print a line of the way there, cut to 420 characters.
pub fn say(line: impl FnOnce() -> String) {
    let ([said, ..], [cap, ..]) = (&SAID, CAPS);
    print(said, cap, 420, line);
}

/// Print a line about an error, counted apart from [`say`]'s so that those leave room for it.
pub fn say_error(line: impl FnOnce() -> String) {
    let ([_, said, _], [_, cap, _]) = (&SAID, CAPS);
    print(said, cap, 1200, line);
}

/// Print a line about the chamfer's own edges, counted apart from the others.
pub fn say_shape(line: impl FnOnce() -> String) {
    let ([.., said], [.., cap]) = (&SAID, CAPS);
    print(said, cap, 2400, line);
}

/// Print every edge of `b`: its tolerance, interval, curve (start, middle, end, the middle taken
/// over the edge's interval) and the UV curve of each of its uses.
pub fn say_body(k: &Kernel, b: &Brep, title: &str) {
    if !on() {
        return;
    }
    let ends = |c: &crate::curve::curve::Curve, ivl: &crate::geom::extent1d::Extent1d| {
        let at = |t: f64| {
            c.evaluate_point(k, t).map_or_else(
                |_| "-".to_owned(),
                |p| format!("({:.9}, {:.9}, {:.9})", p.x, p.y, p.z),
            )
        };
        format!(
            "{} {} {}",
            at(ivl.min()),
            at(ivl.evaluate(0.5)),
            at(ivl.max())
        )
    };
    say_shape(|| {
        format!(
            "{title}: {} edges, body tol {:e}",
            b.edge_list().len(),
            b.tolerance()
        )
    });
    for &id in b.edge_list() {
        let Ok(e) = b.edge(id) else { continue };
        let Some(c) = e.curve.as_ref() else {
            say_shape(|| format!("{title}: {id:?} no curve"));
            continue;
        };
        let natural = c.natural_interval();
        let mut uses = String::new();
        for eu in edge::edgeuses(b, id, None, None).unwrap_or_default() {
            let Ok(rec) = b.edgeuse(eu) else { continue };
            if let Some(uv) = rec.uv_trim_curve.as_ref() {
                uses += &format!(
                    " | {eu:?} {:?} uv {}",
                    rec.orientation,
                    ends(uv, &uv.natural_interval())
                );
            }
        }
        say_shape(|| {
            format!(
                "{title}: {id:?} tol {:e} interval {:?}..{:?} natural {:?}..{:?} {} at {}{uses}",
                e.tolerance,
                e.interval.min(),
                e.interval.max(),
                natural.min(),
                natural.max(),
                short(c.kind(), 12),
                ends(c, &e.interval)
            )
        });
    }
}

/// The kernel's functions on the way here, the innermost first.
#[must_use]
pub fn callers() -> String {
    std::backtrace::Backtrace::force_capture()
        .to_string()
        .lines()
        .filter(|l| l.contains("solidcore") && l.contains("::"))
        .take(24)
        .map(|l| l.trim().replace("solidcore_", ""))
        .collect::<Vec<_>>()
        .join(" < ")
}

#[allow(clippy::print_stderr)]
fn print(said: &AtomicUsize, cap: usize, width: usize, line: impl FnOnce() -> String) {
    if !on() || said.fetch_add(1, Ordering::Relaxed) >= cap {
        return;
    }
    let text: String = line().chars().take(width).collect();
    let thread = std::thread::current();
    eprintln!(
        "PROBE38168B [{}] {}",
        thread.name().unwrap_or("-"),
        text.replace('\n', " ")
    );
}

/// [`say`] where `when`.
pub fn say_if(when: bool, line: impl FnOnce() -> String) {
    if when {
        say(line);
    }
}

/// The first `n` characters of `v` as `Debug` writes it.
pub fn short(v: &dyn core::fmt::Debug, n: usize) -> String {
    format!("{v:?}").chars().take(n).collect()
}

/// Keep a failure built at `at`.
pub fn built(at: &core::panic::Location<'_>, text: impl FnOnce() -> String) {
    if !on() {
        return;
    }
    let place = format!("{}:{}", at.file(), at.line());
    let all = ALL.fetch_add(1, Ordering::Relaxed);
    let text: String = text().chars().take(170).collect();
    let mut kept = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = kept.iter_mut().find(|e| e.0 == place) {
        entry.1 += 1;
        entry.2 = text;
        entry.3 = all;
    } else {
        kept.push((place, 1, text, all));
    }
}

/// Print the last `n` places a failure was built at, the newest first, and forget them all.
pub fn flush(n: usize) {
    if !on() {
        return;
    }
    let mut kept = {
        let mut held = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *held)
    };
    kept.sort_by_key(|e| std::cmp::Reverse(e.3));
    for (place, times, text, last) in kept.into_iter().take(n) {
        say_error(|| format!("failure #{last} x{times} at {place}: {text}"));
    }
}
