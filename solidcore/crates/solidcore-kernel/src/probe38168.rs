//! Temporary probe for solidcraft#38168: what the kernel decided on the way, printed only in a
//! process started with `PROBE38168B` set. To be taken out again.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The lines one process prints at most: of the way there, and of the errors themselves.
const CAPS: [usize; 2] = [32, 18];

static SAID: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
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
    let ([said, _], [cap, _]) = (&SAID, CAPS);
    print(said, cap, 420, line);
}

/// Print a line about an error, counted apart from [`say`]'s so that those leave room for it.
pub fn say_error(line: impl FnOnce() -> String) {
    let ([_, said], [_, cap]) = (&SAID, CAPS);
    print(said, cap, 1200, line);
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
