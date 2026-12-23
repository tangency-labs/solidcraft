//! Temporary, for one CI run of #37808 and never to be merged: prints what the proto topology
//! does with the crossings near a few places, and can put back the rule from before that pull
//! request. Off unless a test calls [`start`].

use crate::math::Point3;
use core::sync::atomic::{AtomicBool, Ordering};
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

/// The most lines one run prints; the rest are counted.
const MOST_LINES: usize = 200;

/// Whether lines are printed.
static ON: AtomicBool = AtomicBool::new(false);
/// Whether a vertex definition is reused by the rule before #37808.
static OLD_RULE: AtomicBool = AtomicBool::new(false);
/// The run printed now.
static RUN: Mutex<Option<Run>> = Mutex::new(None);

/// One run: its name, the boxes (lowest and highest corner) it prints about, and its lines.
struct Run {
    name: String,
    boxes: Vec<[[f64; 3]; 2]>,
    seen: BTreeSet<String>,
    printed: usize,
    repeated: usize,
    cut: usize,
}

/// Starts printing under `name` about what lies in `boxes`, with the rule before #37808 when
/// `old_rule`.
pub fn start(name: &str, old_rule: bool, boxes: &[[[f64; 3]; 2]]) {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    *run = Some(Run {
        name: name.to_owned(),
        boxes: boxes.to_vec(),
        seen: BTreeSet::new(),
        printed: 0,
        repeated: 0,
        cut: 0,
    });
    OLD_RULE.store(old_rule, Ordering::SeqCst);
    ON.store(true, Ordering::SeqCst);
}

/// Stops printing and puts the pull request's rule back.
pub fn stop() {
    ON.store(false, Ordering::SeqCst);
    OLD_RULE.store(false, Ordering::SeqCst);
    let run = RUN.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(r) = run {
        eprintln!(
            "PROBE37808 {} | end: {} lines printed, {} repeats left out since the last, {} past the most",
            r.name, r.printed, r.repeated, r.cut
        );
    }
}

/// Whether a run is printing.
pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Whether the rule before #37808 is in force.
pub(crate) fn old_rule() -> bool {
    OLD_RULE.load(Ordering::Relaxed)
}

/// Whether a run is printing and `p` lies in one of its boxes.
pub(crate) fn near(p: Point3) -> bool {
    if !on() {
        return false;
    }
    let run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    run.as_ref().is_some_and(|r| {
        r.boxes.iter().any(|&[[x0, y0, z0], [x1, y1, z1]]| {
            (x0..=x1).contains(&p.x) && (y0..=y1).contains(&p.y) && (z0..=z1).contains(&p.z)
        })
    })
}

/// Prints `text` once for the run; a line it printed already is only counted.
pub(crate) fn line(text: String) {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(r) = run.as_mut() else {
        return;
    };
    if r.seen.contains(&text) {
        r.repeated += 1;
        return;
    }
    if r.printed >= MOST_LINES {
        r.cut += 1;
        return;
    }
    if r.repeated > 0 {
        eprintln!("PROBE37808 {} | ({} repeats left out)", r.name, r.repeated);
        r.repeated = 0;
    }
    eprintln!("PROBE37808 {} | {text}", r.name);
    r.printed += 1;
    r.seen.insert(text);
}

/// `p` to 1e-10.
pub(crate) fn at(p: Point3) -> String {
    format!("({:.10}, {:.10}, {:.10})", p.x, p.y, p.z)
}
