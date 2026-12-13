//! Thread engagement in `inspect.clearance` and `inspect.interference` (#24110): a threaded part
//! of the library seated in a tapped hole of its own thread shares the thread's volume with the
//! hole's wall by design, so the two checks tell such a pair apart from a real collision.
//!
//! A pair is a thread engagement when one body carries an external thread and the other an
//! internal one ([`solidcraft_doc::ThreadInfo`], in the world state, placed with their bodies:
//! `ModelState::threads` for a cosmetic thread, recorded by `parts.insert` for a screw, by
//! `solid.hole` with `thread` for a tapped hole and by `solid.thread`, and
//! `ModelState::modelled_threads` for a thread cut into the body, `modeled: true`), the two are
//! the same thread (series, hand, starts, nominal diameter and pitch: so `M6` and `M6x1` are one)
//! and lie on one axis (`solidcraft_kernel::coaxial_overlap`). The engagement length is how far
//! the two threaded stretches overlap along that axis. A modelled thread counts as a cosmetic one
//! does, on either side of the pair (#27481): its groove and the other thread's ridge share the
//! thread's volume by design too.
//!
//! A screw on the axis of a tapped hole of its size and pitch but of the other hand stays a
//! collision: a right-hand screw does not go into a left-hand thread. Such a pair is listed apart
//! (`thread_hand_mismatches`) so that the hand is given as the reason: a body mirror makes a
//! mirror image of each thread, so the mirrored copy of a right-hand tapped part is tapped
//! left-hand.

use std::collections::HashMap;

use serde_json::Value;
use solidcraft_doc::thread_forms::ThreadHand;
use solidcraft_doc::{ModelState, ThreadInfo};

use crate::Result;
use crate::params::bad;
use crate::schema::clearance::{IGNORE_THREAD_ENGAGEMENT_MESSAGE, ThreadEngagement, ThreadHandMismatch};

/// How far two thread axes may lie apart and still be one (mm).
const AXIS_DISTANCE_TOL: f64 = 0.01;
/// How far two thread axes may turn from parallel or antiparallel (the sine of the angle between
/// them, about the angle in radians).
const AXIS_ANGLE_TOL: f64 = 1e-4;
/// Nominal diameters and pitches that differ by less than this are the same (mm).
const SIZE_TOL: f64 = 1e-3;
/// Threaded stretches that overlap by no more than this do not engage (mm).
const MIN_ENGAGEMENT_MM: f64 = 1e-6;

/// The `ignore_thread_engagement` parameter: true leaves thread engagements out of the findings.
pub(super) fn ignore_requested(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("ignore_thread_engagement") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, IGNORE_THREAD_ENGAGEMENT_MESSAGE)),
    }
}

/// The threads of a world state, cosmetic and modelled, by the body they are on.
pub(super) struct ThreadIndex<'a> {
    by_body: HashMap<&'a str, Vec<&'a ThreadInfo>>,
}

impl<'a> ThreadIndex<'a> {
    pub(super) fn new(st: &'a ModelState) -> Self {
        let mut by_body: HashMap<&str, Vec<&ThreadInfo>> = HashMap::new();
        for t in st.threads.iter().chain(st.modelled_threads.values().flatten()) {
            by_body.entry(t.body.as_str()).or_default().push(t);
        }
        Self { by_body }
    }

    /// The engagement of bodies `a` and `b`, when one is a threaded part in a tapped hole of the
    /// other; its `a` is the body with the external thread. The longest, when there are several.
    pub(super) fn engagement(&self, a: &str, b: &str) -> Option<ThreadEngagement> {
        let mut best: Option<ThreadEngagement> = None;
        for (outer, inner, screw, hole) in self.facing(a, b) {
            let length = engaged_length(screw, hole);
            if length > MIN_ENGAGEMENT_MM && best.as_ref().is_none_or(|e| length > e.engagement_length_mm) {
                best = Some(ThreadEngagement {
                    a: outer.to_string(),
                    b: inner.to_string(),
                    designation: screw.designation.clone(),
                    engagement_length_mm: length,
                });
            }
        }
        best
    }

    /// When bodies `a` and `b` are no thread engagement but one is a screw on the axis of a tapped
    /// hole of the other whose thread is the screw's in all but the hand: the pair, its `a` the
    /// screw. The longest overlap along the axis, when there are several.
    pub(super) fn hand_mismatch(&self, a: &str, b: &str) -> Option<ThreadHandMismatch> {
        if self.engagement(a, b).is_some() {
            return None;
        }
        let mut best: Option<ThreadHandMismatch> = None;
        for (outer, inner, screw, hole) in self.facing(a, b) {
            if screw.hand == hole.hand || !same_size(screw, hole) {
                continue;
            }
            let length = axial_overlap(screw, hole);
            if length > MIN_ENGAGEMENT_MM && best.as_ref().is_none_or(|m| length > m.overlap_length_mm) {
                best = Some(ThreadHandMismatch {
                    a: outer.to_string(),
                    b: inner.to_string(),
                    designation: screw.designation.clone(),
                    screw_hand: hand_name(screw.hand).to_string(),
                    hole_hand: hand_name(hole.hand).to_string(),
                    overlap_length_mm: length,
                });
            }
        }
        best
    }

    /// The pairs of `pairs` (two bodies by name) that are a screw in a tapped hole of the other
    /// hand ([`Self::hand_mismatch`]).
    pub(super) fn hand_mismatches<'p>(&self, pairs: impl IntoIterator<Item = (&'p str, &'p str)>) -> Vec<ThreadHandMismatch> {
        if self.by_body.is_empty() {
            return Vec::new();
        }
        pairs.into_iter().filter_map(|(a, b)| self.hand_mismatch(a, b)).collect()
    }

    /// Each external thread on one of `a` and `b` with each internal thread on the other: the
    /// screw's body, the tapped body, the screw's thread and the hole's.
    fn facing<'s>(&'s self, a: &'s str, b: &'s str) -> impl Iterator<Item = (&'s str, &'s str, &'a ThreadInfo, &'a ThreadInfo)> + 's {
        [(a, b), (b, a)].into_iter().flat_map(move |(outer, inner)| {
            let screws = self.by_body.get(outer).map_or(&[][..], Vec::as_slice);
            let holes = self.by_body.get(inner).map_or(&[][..], Vec::as_slice);
            screws
                .iter()
                .copied()
                .filter(|t| !t.internal)
                .flat_map(move |screw| holes.iter().copied().filter(|t| t.internal).map(move |hole| (outer, inner, screw, hole)))
        })
    }

    /// `items` (pairs of bodies, named by `names`) without the thread engagements when `ignore`;
    /// each engagement found is added to `found` either way.
    pub(super) fn sift<T>(&self, items: Vec<T>, names: impl Fn(&T) -> (&str, &str), ignore: bool, found: &mut Vec<ThreadEngagement>) -> Vec<T> {
        if self.by_body.is_empty() {
            return items;
        }
        items
            .into_iter()
            .filter(|item| {
                let (a, b) = names(item);
                match self.engagement(a, b) {
                    Some(e) => {
                        found.push(e);
                        !ignore
                    }
                    None => true,
                }
            })
            .collect()
    }
}

/// How far an external thread `screw` and an internal thread `hole` overlap along their axis:
/// 0 when they are not the same thread, or not on one axis.
fn engaged_length(screw: &ThreadInfo, hole: &ThreadInfo) -> f64 {
    if screw.hand != hole.hand || !same_size(screw, hole) {
        return 0.0;
    }
    axial_overlap(screw, hole)
}

/// Whether two threads are one size: series, starts, nominal diameter and pitch (not the hand).
fn same_size(screw: &ThreadInfo, hole: &ThreadInfo) -> bool {
    screw.series == hole.series
        && screw.starts == hole.starts
        && (screw.major_diameter - hole.major_diameter).abs() <= SIZE_TOL
        && (screw.pitch - hole.pitch).abs() <= SIZE_TOL
}

/// How far two threaded stretches overlap along their common axis: 0 when they are not on one
/// axis.
fn axial_overlap(screw: &ThreadInfo, hole: &ThreadInfo) -> f64 {
    let axis = |t: &ThreadInfo| -> ([f64; 3], [f64; 3], (f64, f64)) { (t.axis_point.into(), t.axis.vec().into(), (t.start, t.end)) };
    solidcraft_kernel::coaxial_overlap(axis(screw), axis(hole), AXIS_DISTANCE_TOL, AXIS_ANGLE_TOL)
}

/// A thread's hand as the replies write it.
fn hand_name(hand: ThreadHand) -> &'static str {
    match hand {
        ThreadHand::Right => "right",
        ThreadHand::Left => "left",
        ThreadHand::Both => "both",
    }
}
