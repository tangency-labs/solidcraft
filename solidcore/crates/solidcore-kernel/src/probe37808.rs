//! Temporary, for CI runs of #37808 and never to be merged: prints what the proto topology does
//! with the crossings near a few places, and can put another [`Rule`] in the place of that pull
//! request's. Off unless a test calls [`start`].

use crate::math::Point3;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

/// The most lines one run prints; the rest are counted.
const MOST_LINES: usize = 200;

/// Whether lines are printed.
static ON: AtomicBool = AtomicBool::new(false);
/// The [`Rule`] in force, as its number.
static RULE: AtomicU8 = AtomicU8::new(0);
/// The run printed now.
static RUN: Mutex<Option<Run>> = Mutex::new(None);

/// When a further crossing reuses a vertex definition that lies past the combine tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The pull request's: the vertex covering it is under the check's ceiling.
    New = 0,
    /// The one before it: the vertex covering it is under the ratio limit, half that ceiling.
    Old = 1,
    /// Not in the pull request, tried here: under the ratio limit as before; between it and the
    /// ceiling only where one vertex at any crossing the definition was given covers every other
    /// one under the ceiling, and that vertex reaches no other definition.
    Spread = 2,
}

/// One run: its name, the boxes (lowest and highest corner) it prints about, and its lines.
struct Run {
    name: String,
    boxes: Vec<[[f64; 3]; 2]>,
    seen: BTreeSet<String>,
    /// Every crossing each vertex definition was given, by the definition's index.
    held: BTreeMap<u32, Vec<Point3>>,
    printed: usize,
    repeated: usize,
    cut: usize,
}

/// Starts printing under `name` about what lies in `boxes`, by `rule`.
pub fn start(name: &str, rule: Rule, boxes: &[[[f64; 3]; 2]]) {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    *run = Some(Run {
        name: name.to_owned(),
        boxes: boxes.to_vec(),
        seen: BTreeSet::new(),
        held: BTreeMap::new(),
        printed: 0,
        repeated: 0,
        cut: 0,
    });
    RULE.store(rule as u8, Ordering::SeqCst);
    ON.store(true, Ordering::SeqCst);
}

/// Stops printing and puts the pull request's rule back.
pub fn stop() {
    ON.store(false, Ordering::SeqCst);
    RULE.store(Rule::New as u8, Ordering::SeqCst);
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

/// Whether `rule` is in force.
pub(crate) fn uses(rule: Rule) -> bool {
    RULE.load(Ordering::Relaxed) == rule as u8
}

/// Notes that the vertex definition numbered `vd` was given a crossing at `p`.
pub(crate) fn hold(vd: u32, p: Point3) {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = run.as_mut() {
        r.held.entry(vd).or_default().push(p);
    }
}

/// How far `p` is from the farthest crossing the vertex definition numbered `vd` was given.
pub(crate) fn farthest_held(vd: u32, p: Point3) -> f64 {
    let run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    run.as_ref()
        .and_then(|r| r.held.get(&vd))
        .map_or(0.0, |ps| {
            ps.iter().map(|q| q.distance(p)).fold(0.0, f64::max)
        })
}

/// Forgets the crossings: another operation numbers its definitions from 0 again.
pub(crate) fn forget() {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = run.as_mut() {
        r.held.clear();
    }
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
