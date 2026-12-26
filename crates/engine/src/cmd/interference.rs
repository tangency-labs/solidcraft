//! Interference (`inspect.interference`): the pairs of bodies that share volume, and how much.
//!
//! Pairs are pruned by exact boxes first (sort and sweep), then by certified contact:
//! bodies whose boundaries stay apart and neither encloses the other are
//! clear without a boolean. Two solids whose exact faces cross or nearly touch skip that test and
//! go straight to the boolean, which answers them exactly for far less than certifying a narrow
//! gap costs ([`NearFaces`]). The pairs left are intersected exactly
//! and measured, in parallel on desktop (one after another in the browser), the slowest first,
//! under a time budget: pairs not finished when it runs out are listed as not checked rather
//! than holding the call. The shared part is measured as `solidcraft_kernel::measure` measures
//! it (its mass properties alone). A pair whose bodies have not changed or moved since a call
//! answered it is answered as it was, without its contact test or boolean ([`PairCache`]).

use cad_geom::det::DetMath;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use solidcraft_geom::Aabb3;
use solidcraft_kernel::profile::KernelTimes;
use solidcraft_kernel::{Body, KernelFormMask};

use crate::params::{bad, num, string_list};
use crate::schema::clearance::{Overlap, OverlapBounds, Unchecked};
use crate::schema::interference::{InterferenceResult, PairTime, PlacedOverlap, PlacedUnchecked};
use crate::{Result, Session};
use solidcraft_doc::clash_review::{ClashDecision, Decision};

/// Most pairs with overlapping bounding boxes one call intersects.
pub(crate) const MAX_INTERFERENCE_PAIRS: usize = 20_000;
/// The time budget when the call gives none (s): under the 300 s an MCP client waits for a tool.
pub(crate) const DEFAULT_BUDGET_S: f64 = 240.0;
/// The longest time budget a call may ask for (s).
const MAX_BUDGET_S: f64 = 86_400.0;
/// Why a mesh body is listed under `unchecked` (here and in `inspect.clearance`).
pub(super) const MESH_NOT_CHECKED: &str = "mesh body: not checked";
/// Why a pair with an open body (surface body, open shell) is listed under `unchecked` (here and
/// in `inspect.clearance`): no volume is enclosed, so no overlap volume can be measured.
pub(super) const OPEN_BODY_NOT_CHECKED: &str =
    "open body: not checked (a surface or open shell encloses no volume, so an overlap cannot be measured)";
/// `against: "*"`: every body.
pub(crate) const AGAINST_ALL: &str = "*";
/// Most pairs listed under `slowest`.
const SLOWEST: usize = 8;

/// Per-body cached `(volume, bbox)` from [`solidcraft_kernel::measure_mass`], indexed by body
/// index so bodies participating in multiple overlapping pairs are measured at most once.
pub(crate) type MassSlot = OnceLock<Option<(f64, Aabb3)>>;

/// One pair to intersect exactly: the bodies (cheap clones sharing the solids) and their names.
struct Job {
    pair: usize,
    a_idx: usize,
    b_idx: usize,
    a: Body,
    b: Body,
    names: (String, String),
    /// Faces of one times faces of the other: the slowest pairs start first.
    cost: usize,
    /// The size a shared volume is measured against: the first body's, or the smaller one's
    /// when one is an envelope, so a large envelope does not pass a small overlap as clear.
    size: f64,
    /// One of the pair is an envelope: a shared volume too small to count is listed as not
    /// checked rather than cleared, as the parts inside may be smaller than the size it allows.
    envelope: bool,
}

/// What an exact check of one pair came to.
enum Outcome {
    Hit(Overlap),
    BelowThreshold,
    Clear,
    Unchecked(String),
}

/// One pair's answer and where its time went.
struct Done {
    outcome: Outcome,
    ms: f64,
    kernel: KernelTimes,
}

/// What the contact phase says of a pair before any boolean.
pub(super) enum Contact {
    /// Cleared, by the boxes or the exact contact test.
    Apart,
    /// The exact contact test says the two meet.
    Meets,
    /// Two solids whose exact faces come within [`NEAR_FRACTION`] of each other ([`NearFaces`]):
    /// intersected without the exact contact test, whose certificate costs most there and which
    /// the boolean replaces.
    Near,
    Undecided,
    TimedOut,
}

/// A pair of solids closer than this fraction of the smaller one's size goes to the boolean
/// without the exact contact test ([`NearFaces`]). Certifying a narrow gap means refining both
/// boundaries down to it: on a real assembly a pin 0.1 mm clear of its bore took 95 to 135 s, a
/// washer 0.5 mm clear of a flange 20 to 60 s, a block 1.1 mm (2.4% of its size) clear of a
/// plate 11 s, each where the boolean answers in about a second. Gaps of 5% and more were
/// cleared in milliseconds to a second.
const NEAR_FRACTION: f64 = 0.05;

/// Each body's exact face boxes ([`Body::face_boxes`]), fetched once for all the pairs it is in,
/// when a pair first needs them; none for a body the kernel cannot box (a mesh) or that gives a
/// box that is empty or not finite.
pub(super) struct NearFaces(Vec<OnceLock<Option<Vec<Aabb3>>>>);

impl NearFaces {
    pub(super) fn new(bodies: usize) -> Self {
        NearFaces((0..bodies).map(|_| OnceLock::new()).collect())
    }

    fn boxes<'a>(&'a self, bodies: &[&solidcraft_doc::ModelBody], k: usize) -> Option<&'a [Aabb3]> {
        let boxes = self.0.get(k)?.get_or_init(|| {
            let all = bodies.get(k)?.body.face_boxes()?;
            all.iter().all(|x| !x.is_empty() && x.min.is_finite() && x.max.is_finite()).then_some(all)
        });
        boxes.as_deref()
    }

    /// The contact phase of bodies `i` and `j`: their boxes, then for two solids whether their
    /// faces come near ([`near_faces`]), then the exact contact test.
    pub(super) fn contact(&self, bodies: &[&solidcraft_doc::ModelBody], i: usize, j: usize) -> Contact {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else {
            return Contact::Undecided;
        };
        if solidcraft_kernel::apart(&a.body, &b.body).unwrap_or(false) {
            return Contact::Apart;
        }
        if !a.is_surface()
            && !b.is_surface()
            && let (Some(fa), Some(fb)) = (self.boxes(bodies, i), self.boxes(bodies, j))
            && near_faces((&a.body, fa), (&b.body, fb))
        {
            return Contact::Near;
        }
        match a.body.meets(&b.body) {
            Ok(false) => Contact::Apart,
            Ok(true) => Contact::Meets,
            Err(_) => Contact::Undecided,
        }
    }
}

/// Whether two solids' exact faces come within their reach: [`NEAR_FRACTION`] of the smaller
/// one's size plus both tolerances. Only the faces whose boxes come within the reach of a face
/// box of the other body can (a face further than that from a box holding the other face is
/// further from that face), and those are measured on their trimmed faces in one
/// [`solidcraft_kernel::faces_closest`]. Only routes the pair: near, it is intersected without
/// the exact contact test; otherwise, or when the faces cannot be measured, that test decides.
/// Neither way clears a pair.
fn near_faces((a, boxes_a): (&Body, &[Aabb3]), (b, boxes_b): (&Body, &[Aabb3])) -> bool {
    let reach = NEAR_FRACTION * a.size().min(b.size()) + a.tolerance() + b.tolerance();
    if !reach.is_finite() {
        return false;
    }
    // The faces of each body within reach of the other body's faces' box, then of one of its
    // faces.
    let all = |boxes: &[Aabb3]| boxes.iter().fold(Aabb3::EMPTY, |held, x| held.union(x)).inflated(reach);
    let (all_a, all_b) = (all(boxes_a), all(boxes_b));
    let candidates =
        |mine: &[Aabb3], theirs: &Aabb3| -> Vec<usize> { mine.iter().enumerate().filter(|(_, x)| x.meets(theirs)).map(|(f, _)| f).collect() };
    let (cand_a, cand_b) = (candidates(boxes_a, &all_b), candidates(boxes_b, &all_a));
    let (mut faces_a, mut taken_b) = (Vec::new(), vec![false; cand_b.len()]);
    for &fa in &cand_a {
        let Some(grown) = boxes_a.get(fa).map(|x| x.inflated(reach)) else { continue };
        let mut hit = false;
        for (k, &fb) in cand_b.iter().enumerate() {
            if boxes_b.get(fb).is_some_and(|y| grown.meets(y)) {
                hit = true;
                if let Some(t) = taken_b.get_mut(k) {
                    *t = true;
                }
            }
        }
        if hit {
            faces_a.push(fa);
        }
    }
    let faces_b: Vec<usize> = cand_b.iter().zip(&taken_b).filter(|&(_, &t)| t).map(|(&fb, _)| fb).collect();
    if faces_a.is_empty() || faces_b.is_empty() {
        return false;
    }
    matches!(solidcraft_kernel::faces_closest(a, &faces_a, b, &faces_b), Ok(Some(d)) if d.distance <= reach)
}

/// Most pairs [`PairCache`] keeps; it starts over when full.
const MAX_CACHED: usize = 2 * MAX_INTERFERENCE_PAIRS;

/// A pair in [`PairCache`]: the two bodies' geometry where they stand
/// ([`solidcraft_doc::ModelBody::geometry_key`]), in the pair's order, and the rest a pair's answer
/// is made of: whether one of the two is an envelope, and whether each is an open body.
type PairKey = (u64, u64, [bool; 3]);

/// Pairs answered before, as `inspect.clearance` keeps its own ([`super::clearance::PairCache`]).
/// A pair's answer comes from its two bodies alone, and the key holds everything it is made of,
/// so the answer kept is the one checking the pair again gives. Only complete answers are kept:
/// never a pair the time budget left, a check that could not tell (`unchecked`), a pair whose
/// contact test failed, nor anything from a call that was cancelled.
#[derive(Default)]
pub(crate) struct PairCache {
    answers: HashMap<PairKey, Answer>,
    /// The contact tests and exact checks the calls started, for the tests.
    #[cfg(test)]
    work: (usize, usize),
}

impl PairCache {
    pub(crate) fn clear(&mut self) {
        self.answers.clear();
    }

    /// Counts the contact tests and exact checks a call started.
    #[cfg(test)]
    fn count(&mut self, contact_tests: usize, checks: usize) {
        self.work.0 += contact_tests;
        self.work.1 += checks;
    }
}

/// What a complete check of one pair came to.
#[derive(Clone, Copy)]
enum Answer {
    /// The exact contact test cleared it, without a boolean.
    Apart,
    /// A pair with an open body that its contact test does not clear: listed as not checked.
    Open,
    /// Intersected exactly: what the two share and the time the check took.
    Intersected(Intersection, Took),
}

/// The cache distinguishes a positive volume too small to count as a hit from no shared volume.
#[derive(Clone, Copy)]
enum Intersection {
    Hit(Shared),
    BelowThreshold,
    Empty,
}

/// The time an exact check took when it ran: a pair taken from [`PairCache`] is listed with it in
/// `slowest` and the kernel times, as the reply listed it then.
#[derive(Clone, Copy)]
struct Took {
    ms: f64,
    kernel: KernelTimes,
}

/// The numbers of an [`Overlap`], without the names: they are the call's.
#[derive(Clone, Copy)]
struct Shared {
    volume_mm3: f64,
    area_mm2: f64,
    min: [f64; 3],
    max: [f64; 3],
    center: [f64; 3],
}

impl Shared {
    fn of(o: &Overlap) -> Self {
        Shared { volume_mm3: o.volume_mm3, area_mm2: o.area_mm2, min: o.bbox.min, max: o.bbox.max, center: o.center }
    }

    fn overlap(self, a: String, b: String) -> Overlap {
        Overlap {
            a,
            b,
            volume_mm3: self.volume_mm3,
            area_mm2: self.area_mm2,
            bbox: OverlapBounds { min: self.min, max: self.max },
            center: self.center,
        }
    }
}

/// A pair's intersection answer, or `None` when the time budget left the pair unchecked.
enum Answered {
    Now(Option<Done>),
    Before(Intersection, Took),
}

pub(super) fn interference(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.interference";
    let started = web_time::Instant::now();
    let budget_s = match p.get("budget_s") {
        None | Some(Value::Null) => DEFAULT_BUDGET_S,
        Some(_) => match num(p, "budget_s") {
            Some(v) if v > 0.0 && v <= MAX_BUDGET_S => v,
            _ => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
        },
    };
    let budget = std::time::Duration::from_secs_f64(budget_s);
    let limit = match p.get("limit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad(cmd, "`limit` must be a whole number of 0 or more (0 lists no overlap, for the totals)"))?,
        ),
    };
    let want = string_list(cmd, p, "bodies")?;
    // `against`, as in inspect.clearance: only pairs with one body in `bodies` and the other
    // here. Absent or `null`: every pair of `bodies`. An empty list pairs nothing. `"*"`: every
    // body, so `bodies` against the rest of the design.
    let against_all = p.get("against").and_then(Value::as_str) == Some(AGAINST_ALL);
    let against = if against_all || p.get("against").is_none_or(Value::is_null) { None } else { Some(string_list(cmd, p, "against")?) };
    let skip = super::clearance::read_skip_within(p, cmd)?;
    let use_envelopes = super::envelopes::use_envelopes(p, cmd)?;
    let ignore_engaged = super::thread_engagement::ignore_requested(p, cmd)?;
    let from_drill = super::thread_engagement::from_drill_requested(p, cmd)?;
    let st = s.world_state()?;
    // A name that is no body is refused, as inspect.clearance refuses it. Dropped, a misspelled
    // body was never checked and the answer read as no interference (#9740).
    if let Some(n) = want.iter().chain(against.iter().flatten()).find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, super::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    // Component envelopes are left out unless named; with `envelopes`, each stands in for the
    // bodies inside it, a body named inside one meaning it.
    let envelopes = super::envelopes::Envelopes::of(s, &st);
    let stand = |names: Vec<String>| -> Vec<String> {
        if use_envelopes { names.iter().map(|n| envelopes.standing_in(n).to_string()).collect() } else { names }
    };
    let want: Vec<String> = stand(want);
    let against: Option<Vec<String>> = if against_all && !want.is_empty() {
        Some(st.bodies.iter().map(|b| b.name.clone()).filter(|n| envelopes.by_default(n, use_envelopes)).collect())
    } else {
        against.map(stand)
    };
    let in_against = |name: &String| against.as_ref().is_some_and(|a| a.contains(name));
    // Without `bodies`, every body but those in `against`; a body named in both is in both.
    let is_subject = |name: &String| {
        if want.is_empty() { envelopes.by_default(name, use_envelopes) && !in_against(name) } else { want.contains(name) }
    };
    let taken = |name: &String| is_subject(name) || in_against(name);
    let (meshes_left, bodies): (Vec<&solidcraft_doc::ModelBody>, Vec<&solidcraft_doc::ModelBody>) =
        st.bodies.iter().filter(|b| taken(&b.name)).partition(|b| b.body.is_mesh());
    // The kernel forms this call makes (the exact box of a body placed with a turn, the contact
    // tests, the booleans) are let go when it returns, as inspect.clearance lets go of its own; a
    // form a body held before stays.
    let initial_forms: Vec<KernelFormMask> = bodies.iter().map(|b| b.body.kernel_forms_snapshot()).collect();
    let _form_guard = super::clearance::KernelFormGuard { bodies: &bodies, initial: &initial_forms };
    // Each body's roles, for `against`.
    let roles: Vec<(bool, bool)> = bodies.iter().map(|b| (is_subject(&b.name), in_against(&b.name))).collect();

    // Prune by bounding boxes first (sort and sweep), so the cost follows the pairs that can
    // touch rather than the square of the body count.
    let body_box = |b: &&solidcraft_doc::ModelBody| b.body.exact_bounds().map(|bb| bb.inflated(2.0 * b.body.tolerance())).unwrap_or(Aabb3::EMPTY);
    let boxes: Vec<Aabb3> = if bodies.len() > 1 {
        solidcraft_kernel::map_on_threads(&bodies, 16, body_box).into_iter().map(|r| r.unwrap_or(Aabb3::EMPTY)).collect()
    } else {
        bodies.iter().map(body_box).collect()
    };
    // Where each body sits (#5963): its occurrence path, for `exclude_pairs` and the reply.
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let path_of = |name: &str| paths.get(name).map_or(&[][..], Vec::as_slice);
    // `against` and `skip_within` as inspect.clearance applies them: with `against`, a pair has
    // one body in `bodies` and the other in `against` (a body in both pairs with either); each
    // unordered pair is listed once, never a body with itself. `skip_within` drops the pairs
    // inside one occurrence or one placed component. Neither given: every pair stays.
    let in_scope = |&(i, j): &(usize, usize)| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return true };
        let paired = against.is_none() || {
            let (ri, rj) = (roles.get(i).copied().unwrap_or_default(), roles.get(j).copied().unwrap_or_default());
            (ri.0 && rj.1) || (rj.0 && ri.1)
        };
        paired && super::clearance::skip_keeps_pair(skip, path_of(&a.name), path_of(&b.name))
    };
    // The cap counts only the pairs in scope.
    let (pairs, skipped) = super::joints::overlapping_pairs_where(&boxes, MAX_INTERFERENCE_PAIRS, |i, j| in_scope(&(i, j)));
    let excluded = excluded_pairs(s, p, &st, cmd)?;
    // With `envelopes`, a body named in a pair means the envelope standing in for it.
    let matches = |side: &Side, name: &str| match side {
        Side::Body(n) => n == name || (use_envelopes && envelopes.standing_in(n) == name),
        Side::Occurrence(o) => path_of(name).contains(o),
        Side::GoneBody(_) => false,
    };
    let left_out = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return false };
        // An envelope around the other body is no finding.
        envelopes.encloses(&a.name, &b.name)
            || excluded.iter().any(|e| (matches(&e.a, &a.name) && matches(&e.b, &b.name)) || (matches(&e.a, &b.name) && matches(&e.b, &a.name)))
    };
    let before = pairs.len();
    let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !left_out(i, j)).collect();
    let pairs_excluded = before - pairs.len();
    let place = |name: &str| super::motion::part_place(&s.doc, path_of(name));
    let placed = |u: Unchecked| PlacedUnchecked { a_part: place(&u.a), b_part: u.b.as_deref().map(place), unchecked: u };

    // A pair answered by an earlier call is answered as it was ([`PairCache`]), under the names
    // its bodies have now: its key holds everything its answer is made of.
    let key_of = |&(i, j): &(usize, usize)| -> Option<PairKey> {
        let (a, b) = (bodies.get(i)?, bodies.get(j)?);
        let envelope = envelopes.is_envelope(&a.name) || envelopes.is_envelope(&b.name);
        Some((a.geometry_key()?, b.geometry_key()?, [envelope, a.is_surface(), b.is_surface()]))
    };
    let mut keys: Vec<Option<PairKey>> = pairs.iter().map(key_of).collect();
    let known: Vec<Option<Answer>> = {
        let cache = s.interference_cache.lock().ok();
        keys.iter().map(|k| cache.as_ref().and_then(|c| c.answers.get(k.as_ref()?)).copied()).collect()
    };

    // Then prune by contact: pairs whose boundaries stay apart and neither encloses the other
    // are clear without a boolean. Solids whose faces come near are left to the boolean.
    let unknown: Vec<(usize, usize)> = pairs.iter().zip(&known).filter(|(_, cached)| cached.is_none()).map(|(&pair, _)| pair).collect();
    #[cfg(test)]
    let contact_tests = unknown.len();
    let near = NearFaces::new(bodies.len());
    let contacts = if unknown.is_empty() {
        Vec::new()
    } else {
        super::compare::within_time(budget.saturating_sub(started.elapsed()), || {
            solidcraft_kernel::map_on_threads(&unknown, usize::MAX, |&(i, j)| {
                if started.elapsed() >= budget {
                    return Contact::TimedOut;
                }
                let contact = near.contact(&bodies, i, j);
                if started.elapsed() >= budget {
                    return Contact::TimedOut;
                }
                contact
            })
        })
        .0
    };
    let mut contacts = contacts.into_iter().map(|result| result.unwrap_or(Contact::Undecided));
    let mut jobs = Vec::new();
    let mut cleared = 0usize;
    // Pairs with an open body (a surface body, an open shell): the intersection of solids
    // measures a volume, which such a body does not enclose, so an empty result proves nothing.
    let mut open_pairs: Vec<(String, String)> = Vec::new();
    let mut contact_timeouts = Vec::new();
    // The pairs intersected by an earlier call, with their names, what the two share and the
    // time their check took.
    let mut reused: Vec<(usize, (String, String), Intersection, Took)> = Vec::new();
    // The answers this call completes, by pair, kept for the next call.
    let mut fresh: Vec<(usize, Answer)> = Vec::new();
    for (k, (&(i, j), cached)) in pairs.iter().zip(&known).enumerate() {
        // `contacts` answers the pairs not known, in pair order.
        let contact = if cached.is_some() { None } else { contacts.next() };
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { continue };
        let contact = match (cached, contact) {
            (Some(Answer::Apart), _) => {
                cleared += 1;
                continue;
            }
            (Some(Answer::Open), _) => {
                open_pairs.push((a.name.clone(), b.name.clone()));
                continue;
            }
            (Some(Answer::Intersected(shared, took)), _) => {
                reused.push((k, (a.name.clone(), b.name.clone()), *shared, *took));
                continue;
            }
            (None, Some(contact)) => contact,
            (None, None) => continue,
        };
        if matches!(contact, Contact::Apart) {
            cleared += 1;
            fresh.push((k, Answer::Apart));
            continue;
        }
        if matches!(contact, Contact::TimedOut) {
            contact_timeouts.push((k, (a.name.clone(), b.name.clone()), Answered::Now(None)));
            continue;
        }
        if a.is_surface() || b.is_surface() {
            if matches!(contact, Contact::Meets) {
                fresh.push((k, Answer::Open));
            }
            open_pairs.push((a.name.clone(), b.name.clone()));
            continue;
        }
        // A pair whose contact test failed is intersected, but its answer is not kept: the
        // test is tried again next time.
        if matches!(contact, Contact::Undecided)
            && let Some(key) = keys.get_mut(k)
        {
            *key = None;
        }
        let envelope = envelopes.is_envelope(&a.name) || envelopes.is_envelope(&b.name);
        jobs.push(Job {
            pair: k,
            a_idx: i,
            b_idx: j,
            a: a.body.clone(),
            b: b.body.clone(),
            names: (a.name.clone(), b.name.clone()),
            cost: a.body.face_count().saturating_mul(b.body.face_count()),
            size: if envelope { a.body.size().min(b.body.size()) } else { a.body.size() },
            envelope,
        });
    }
    // The pairs taken from the cache count as intersected, as checking them again would.
    let intersected = jobs.len() + reused.len();
    #[cfg(test)]
    let checks = jobs.len();
    jobs.sort_by(|x, y| y.cost.cmp(&x.cost).then(x.pair.cmp(&y.pair)));
    // The pairs checked now, in the order `run_jobs` answers them: pair order.
    let mut ran: Vec<usize> = jobs.iter().map(|j| j.pair).collect();
    ran.sort_unstable();

    let masses: Arc<[MassSlot]> = (0..bodies.len()).map(|_| OnceLock::new()).collect();
    let left = budget.saturating_sub(started.elapsed());
    let waited = web_time::Instant::now();
    let (done, threads) = run_jobs(jobs, masses, left);
    let waited_ms = waited.elapsed().as_secs_f64() * 1000.0;
    // The intersection answers and the pairs left by the time budget, in pair order.
    let mut answered: Vec<(usize, (String, String), Answered)> = ran
        .into_iter()
        .zip(done)
        .map(|(k, (names, d))| (k, names, Answered::Now(d)))
        .chain(reused.into_iter().map(|(k, names, shared, took)| (k, names, Answered::Before(shared, took))))
        .chain(contact_timeouts)
        .collect();
    answered.sort_unstable_by_key(|x| x.0);

    // Mesh bodies are not intersected: say so, rather than let `count: 0` read as "no overlap".
    let mut unchecked: Vec<PlacedUnchecked> = meshes_left
        .iter()
        .map(|b| placed(Unchecked { a: b.name.clone(), b: None, reason: MESH_NOT_CHECKED.to_string(), distance_mm: None, exact: None }))
        .collect();
    for (a, b) in open_pairs {
        unchecked.push(placed(Unchecked { a, b: Some(b), reason: OPEN_BODY_NOT_CHECKED.to_string(), distance_mm: None, exact: None }));
    }
    let (mut hits, mut timed) = (Vec::new(), Vec::new());
    let mut pairs_below_threshold = 0;
    let (mut not_checked, mut boolean_ms, mut tessellate_ms) = (0usize, 0.0, 0.0);
    // The kernel time of the checks run now, for the profile: a pair taken from the cache took none.
    let mut spent = KernelTimes::default();
    let pair_time = |a: &str, b: &str, took: Took| PairTime {
        a: a.to_string(),
        b: b.to_string(),
        ms: round_ms(took.ms),
        boolean_ms: round_ms(took.kernel.boolean_ms),
        tessellate_ms: round_ms(took.kernel.tessellate_ms),
    };
    for (k, (a, b), answer) in answered {
        let d = match answer {
            // Taken from the cache: listed in `slowest` and the kernel times with the time its
            // check took, as that call listed it.
            Answered::Before(shared, took) => {
                boolean_ms += took.kernel.boolean_ms;
                tessellate_ms += took.kernel.tessellate_ms;
                timed.push((took.ms, pair_time(&a, &b, took)));
                match shared {
                    Intersection::Hit(shared) => {
                        let overlap = shared.overlap(a, b);
                        hits.push(PlacedOverlap { a_part: place(&overlap.a), b_part: place(&overlap.b), overlap, intent: String::new() });
                    }
                    Intersection::BelowThreshold => pairs_below_threshold += 1,
                    Intersection::Empty => {}
                }
                continue;
            }
            Answered::Now(d) => d,
        };
        let Some(d) = d else {
            not_checked += 1;
            unchecked.push(placed(Unchecked {
                a,
                b: Some(b),
                reason: format!("not checked: the time budget of {budget_s} s ran out (budget_s)"),
                distance_mm: None,
                exact: None,
            }));
            continue;
        };
        let took = Took { ms: d.ms, kernel: d.kernel };
        boolean_ms += d.kernel.boolean_ms;
        tessellate_ms += d.kernel.tessellate_ms;
        spent.boolean_ms += d.kernel.boolean_ms;
        spent.tessellate_ms += d.kernel.tessellate_ms;
        timed.push((d.ms, pair_time(&a, &b, took)));
        match d.outcome {
            Outcome::Hit(overlap) => {
                fresh.push((k, Answer::Intersected(Intersection::Hit(Shared::of(&overlap)), took)));
                hits.push(PlacedOverlap { a_part: place(&overlap.a), b_part: place(&overlap.b), overlap, intent: String::new() });
            }
            Outcome::BelowThreshold => {
                pairs_below_threshold += 1;
                fresh.push((k, Answer::Intersected(Intersection::BelowThreshold, took)));
            }
            Outcome::Clear => fresh.push((k, Answer::Intersected(Intersection::Empty, took))),
            // Not kept: a check stopped part way, or a boolean that could not tell, is tried again.
            Outcome::Unchecked(reason) => unchecked.push(placed(Unchecked { a, b: Some(b), reason, distance_mm: None, exact: None })),
        }
    }
    // Nothing a cancelled call worked out is kept: a check it stopped may have answered short.
    let cancelled = solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled();
    if let Ok(mut cache) = s.interference_cache.lock() {
        #[cfg(test)]
        cache.count(contact_tests, checks);
        let keep = if cancelled { Vec::new() } else { fresh };
        for (k, answer) in keep {
            let Some(Some(key)) = keys.get(k).copied() else { continue };
            if cache.answers.len() >= MAX_CACHED {
                cache.answers.clear();
            }
            cache.answers.insert(key, answer);
        }
    }
    // A timing profile of the command (`--profile`) counts the kernel time the workers spent,
    // shared out over the time this thread waited for them (on the calling thread it is counted
    // already).
    if threads > 0 && spent.boolean_ms + spent.tessellate_ms > 0.0 {
        let share = (waited_ms / (spent.boolean_ms + spent.tessellate_ms)).min(1.0);
        solidcraft_kernel::profile::credit(KernelTimes { boolean_ms: spent.boolean_ms * share, tessellate_ms: spent.tessellate_ms * share });
    }
    timed.sort_by(|x, y| y.0.total_cmp(&x.0));
    let slowest: Vec<PairTime> = timed.into_iter().take(SLOWEST).map(|t| t.1).collect();
    // A threaded part in a tapped hole of its own thread is told apart (and left out when asked);
    // one in a tapped hole of its size but of the other hand stays, with the hand as the reason.
    let mut thread_engagements = Vec::new();
    let thread_index = super::thread_engagement::ThreadIndex::new(&st);
    let hits = thread_index.sift(hits, |h| (h.overlap.a.as_str(), h.overlap.b.as_str()), ignore_engaged, &mut thread_engagements);
    // With `thread_from_drill`, a screw in a plain hole at its thread's drill is told apart too, as a guess.
    let mut assumed_thread_engagements = Vec::new();
    let hits = if from_drill {
        thread_index.assume_from_drill(
            &st,
            hits,
            |h| (h.overlap.a.as_str(), h.overlap.b.as_str(), h.overlap.volume_mm3),
            &mut assumed_thread_engagements,
        )
    } else {
        hits
    };
    let thread_hand_mismatches = thread_index.hand_mismatches(hits.iter().map(|h| (h.overlap.a.as_str(), h.overlap.b.as_str())));
    // Each overlap says whether it is meant to be there; the pairs declared here (with a reason)
    // count from now on, here and in each step's delta.
    let declared: Vec<DeclaredOverlap> = excluded.into_iter().filter(|e| e.reason.is_some()).collect();
    let mut hits = hits;
    {
        let intents = Intents::new(s, &st);
        for h in &mut hits {
            h.intent = intent_text(intents.why(&h.overlap.a, &h.overlap.b).as_deref());
        }
    }
    s.declare_overlaps(declared);
    // No pair at all must not read as "no interference": with fewer than two solid bodies, or
    // nothing on one side of `against`, nothing was compared (as inspect.clearance says, #26389).
    let subjects = roles.iter().filter(|r| r.0).count();
    let others = if against.is_some() { roles.iter().filter(|r| r.1).count() } else { subjects };
    let note = (bodies.len() < 2 || subjects == 0 || others == 0).then(|| {
        "no pair of solid bodies was left to check, so nothing was checked for interference and `count: 0` does not mean the bodies are clear: name a second body in `bodies`, or give the others in `against` (\"*\": the rest of the design)"
            .to_string()
    });
    // `limit` lists the largest overlaps only; the count and the volume they share together stay
    // those of them all, with how many the list leaves out.
    let count = hits.len();
    let (total_volume_mm3, omitted) = match limit {
        Some(n) => {
            let total = hits.iter().map(|h| h.overlap.volume_mm3).sum::<f64>();
            hits.sort_by(|x, y| y.overlap.volume_mm3.total_cmp(&x.overlap.volume_mm3));
            hits.truncate(n);
            (Some(total), Some(count - hits.len()))
        }
        None => (None, None),
    };
    let reply = InterferenceResult {
        count,
        total_volume_mm3,
        omitted,
        thread_engagements,
        assumed_thread_engagements,
        thread_hand_mismatches,
        interferences: hits,
        // With `against`, the bodies of `bodies` that were solid, as inspect.clearance counts.
        checked: if against.is_some() { roles.iter().filter(|r| r.0).count() } else { bodies.len() },
        unchecked,
        truncated: skipped > 0,
        skipped_pairs: skipped,
        pairs_candidate: pairs.len(),
        pairs_cleared: cleared,
        pairs_intersected: intersected,
        pairs_below_threshold,
        pairs_not_checked: not_checked,
        pairs_excluded,
        budget_s,
        budget_exceeded: not_checked > 0,
        threads,
        boolean_ms: round_ms(boolean_ms),
        tessellate_ms: round_ms(tessellate_ms),
        slowest,
        ms: round_ms(started.elapsed().as_secs_f64() * 1000.0),
        note,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn round_ms(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// The exact check of one pair: the bodies' intersection, measured.
fn check(job: &Job, masses: &[MassSlot], should_stop: impl Fn() -> bool) -> Done {
    let started = web_time::Instant::now();
    let (outcome, kernel) = solidcraft_kernel::profile::capture(|| {
        check_pair((job.a_idx, &job.a), (job.b_idx, &job.b), &job.names, job.size, job.envelope, masses, should_stop)
    });
    Done { outcome, ms: started.elapsed().as_secs_f64() * 1000.0, kernel }
}

fn check_pair(
    (a_idx, a): (usize, &Body),
    (b_idx, b): (usize, &Body),
    (na, nb): &(String, String),
    size: f64,
    envelope: bool,
    masses: &[MassSlot],
    should_stop: impl Fn() -> bool,
) -> Outcome {
    let threshold = 1e-9 * size.max(1.0).det_powi(3);
    let m = match measure_overlap(
        a,
        b,
        solidcraft_kernel::measure_mass,
        |m| (m.volume > threshold).then(|| impossible_overlap_cached(m, (a_idx, a), (b_idx, b), masses)).flatten(),
        |v| v > threshold,
        true,
        should_stop,
    ) {
        OverlapOutcome::Empty => return Outcome::Clear,
        OverlapOutcome::Unchecked { reason, .. } => return Outcome::Unchecked(reason),
        OverlapOutcome::Measured(m) => m,
    };
    if m.volume > threshold {
        return Outcome::Hit(Overlap {
            a: na.clone(),
            b: nb.clone(),
            volume_mm3: m.volume,
            area_mm2: m.area,
            bbox: OverlapBounds { min: m.bbox.min.into(), max: m.bbox.max.into() },
            center: m.centroid.into(),
        });
    }
    // Under the size's noise floor, but an envelope's parts may be far smaller than the envelope:
    // their overlap could count where the envelopes' does not.
    if envelope && m.volume > 0.0 {
        return Outcome::Unchecked(format!(
            "not checked: the envelopes share {:.3e} mm³, too little to tell from a contact at their size; check the parts inside (envelopes: false)",
            m.volume
        ));
    }
    if m.volume > 0.0 { Outcome::BelowThreshold } else { Outcome::Clear }
}

/// Result of measuring the intersection of two bodies for `inspect.clearance` and
/// `inspect.interference`.
#[derive(Debug)]
pub(crate) enum OverlapOutcome {
    /// Checked intersection was empty, or the two bodies' interiors were certified disjoint.
    Empty,
    /// Measured overlap, either from a checked intersection or from a sanity-verified unchecked
    /// measurement-only fallback when SMLib's `CheckLevel::All` alone refused the temporary
    /// intersection solid while both operands passed SMLib's check.
    Measured(solidcraft_kernel::MassMeasure),
    /// Overlap could not be determined safely; caller reports this pair in `unchecked`.
    /// `measure_distance` is `true` when the caller may still compute a non-boolean fallback
    /// distance for the `unchecked` entry.
    Unchecked {
        reason: String,
        #[cfg_attr(not(test), allow(dead_code))]
        measure_distance: bool,
    },
}

/// Operations used by [`resolve_overlap_with`], factored out so the fallback and sanity-bound
/// state machine can be unit-tested directly.
struct OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled> {
    run_checked: FChecked,
    run_unchecked: FUnchecked,
    measure: FMeasure,
    check_checked_bounds: FCheckedBounds,
    check_unchecked_bounds: FUncheckedBounds,
    accept_unchecked_volume: FAcceptVol,
    is_disjoint: FDisjoint,
    is_cancelled: FCancelled,
}

/// Intersects `a` and `b` for overlap measurement (`inspect.clearance` and `inspect.interference`).
///
/// 1. Runs the checked intersection (`Validation::EachStep`) on `(a, b)`, retrying `(b, a)` if the
///    first order fails or gives a part `check_checked_bounds` refuses (a misread). A checked
///    result is measured with `measure` and checked against `check_checked_bounds`; after a
///    misread, an empty answer clears the pair only when the interiors are certified disjoint.
/// 2. When both checked orders fail and `check_disjoint` is `true`, certifies whether the bodies'
///    interiors are disjoint (`solidcraft_kernel::interiors_disjoint`), returning
///    [`OverlapOutcome::Empty`] when certified.
/// 3. When both checked orders still fail, retries the checked intersection in recentered and
///    rigidly rotated local frames ([`super::clearance::retry_reframed_intersect`]) to resolve
///    pose-dependent radial-sector or seam failures.
/// 4. When a checked order failed solely because SMLib's `CheckLevel::All` rejected the temporary
///    overlap solid while both operands passed SMLib's check
///    ([`solidcraft_kernel::is_result_only_check_refusal`]), retries that order under
///    `Validation::Off` and accepts the temporary measurement only when `accept_unchecked_volume`
///    holds and [`unchecked_overlap_invalid`] certifies its volume, area, bounding box, and
///    centroid against both operands. Otherwise returns [`OverlapOutcome::Unchecked`] with the
///    primary checked error.
///
/// Stops before starting another overlap attempt or measurement when `should_stop` or the active
/// kernel watch reports cancellation.
pub(crate) fn measure_overlap(
    a: &Body,
    b: &Body,
    measure: impl Fn(&Body) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    check_checked_bounds: impl Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    check_disjoint: bool,
    should_stop: impl Fn() -> bool,
) -> OverlapOutcome {
    let intersect = |mode, swapped: bool| {
        let (first, second) = if swapped { (b, a) } else { (a, b) };
        solidcraft_kernel::validating(mode, || solidcraft_kernel::boolean(first, second, solidcraft_kernel::BoolOp::Intersect)).0
    };
    let at = match (a.exact_bounds(), b.exact_bounds()) {
        (Ok(ea), Ok(eb)) => {
            let exact = ea.intersection(&eb);
            if exact.is_empty() { cad_values::Vec3::ZERO } else { exact.center() }
        }
        _ => cad_values::Vec3::ZERO,
    };
    let is_cancelled = || should_stop() || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());
    resolve_overlap_with_reframed(
        OverlapOps {
            run_checked: |swapped| intersect(solidcraft_kernel::Validation::EachStep, swapped),
            run_unchecked: |swapped| intersect(solidcraft_kernel::Validation::Off, swapped),
            measure,
            check_checked_bounds,
            check_unchecked_bounds: |m: &solidcraft_kernel::MassMeasure| unchecked_overlap_invalid(m, a, b),
            accept_unchecked_volume,
            is_disjoint: || check_disjoint && solidcraft_kernel::interiors_disjoint(a, b) == Some(true),
            is_cancelled: &is_cancelled,
        },
        || super::clearance::retry_reframed_intersect(a, b, at, &is_cancelled),
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn resolve_overlap_with<T, FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>(
    ops: OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>,
) -> OverlapOutcome
where
    FChecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FUnchecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FMeasure: Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    FCheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FUncheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FAcceptVol: Fn(f64) -> bool,
    FDisjoint: Fn() -> bool,
    FCancelled: Fn() -> bool,
{
    resolve_overlap_with_reframed(ops, || super::clearance::ReframedIntersect::Failed)
}

fn resolve_overlap_with_reframed<T, FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled, FReframed>(
    ops: OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>,
    retry_reframed: FReframed,
) -> OverlapOutcome
where
    FChecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FUnchecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FMeasure: Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    FCheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FUncheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FAcceptVol: Fn(f64) -> bool,
    FDisjoint: Fn() -> bool,
    FCancelled: Fn() -> bool,
    FReframed: FnOnce() -> super::clearance::ReframedIntersect,
{
    if (ops.is_cancelled)() {
        return OverlapOutcome::Unchecked { reason: "cancelled".into(), measure_distance: false };
    }
    let checked = |swapped| match (ops.run_checked)(swapped) {
        Ok(None) => CheckedOrder::Empty,
        Ok(Some(body)) => match (ops.measure)(&body) {
            Ok(m) => match (ops.check_checked_bounds)(&m) {
                Some(why) => CheckedOrder::Misread(why),
                None => CheckedOrder::Overlap(m),
            },
            Err(e) => CheckedOrder::Unmeasured(e.to_string()),
        },
        Err(e) => CheckedOrder::Failed(e),
    };
    // The caller's bounds check may skip parts under its noise floor (`accept_unchecked_volume`):
    // after a misread, such a part was never checked and is no answer.
    let counts_after_misread = |m: &solidcraft_kernel::MassMeasure| (ops.accept_unchecked_volume)(m.volume);
    let unsettled = match run_both_orders(checked, counts_after_misread, &ops.is_cancelled) {
        BothOrders::Empty => return OverlapOutcome::Empty,
        BothOrders::Overlap(m) => return OverlapOutcome::Measured(m),
        BothOrders::Unmeasured(reason) => return OverlapOutcome::Unchecked { reason, measure_distance: true },
        BothOrders::Cancelled(reason) => return OverlapOutcome::Unchecked { reason, measure_distance: false },
        BothOrders::Unsettled(u) => u,
    };
    if (ops.is_cancelled)() {
        return OverlapOutcome::Unchecked { reason: unsettled.reason(), measure_distance: false };
    }
    if (ops.is_disjoint)() {
        return OverlapOutcome::Empty;
    }
    match retry_reframed() {
        // After a misread, an empty answer is one opinion against another: only a certified
        // disjoint pair (checked above) clears it.
        super::clearance::ReframedIntersect::Empty if unsettled.misread.is_none() => return OverlapOutcome::Empty,
        super::clearance::ReframedIntersect::Empty => {}
        super::clearance::ReframedIntersect::Overlap(m) if unsettled.misread.is_some() && !counts_after_misread(&m) => {}
        super::clearance::ReframedIntersect::Overlap(m) => {
            return if let Some(why) = (ops.check_checked_bounds)(&m) {
                OverlapOutcome::Unchecked { reason: why, measure_distance: false }
            } else {
                OverlapOutcome::Measured(m)
            };
        }
        super::clearance::ReframedIntersect::Cancelled => {
            return OverlapOutcome::Unchecked { reason: unsettled.reason(), measure_distance: false };
        }
        super::clearance::ReframedIntersect::Failed => {}
    }
    match try_unchecked_fallback(
        (unsettled.errs.0.as_ref(), unsettled.errs.1.as_ref()),
        ops.run_unchecked,
        ops.measure,
        ops.accept_unchecked_volume,
        ops.check_unchecked_bounds,
        &ops.is_cancelled,
    ) {
        UncheckedFallback::Measured(m) => OverlapOutcome::Measured(m),
        UncheckedFallback::Cancelled => OverlapOutcome::Unchecked { reason: unsettled.reason(), measure_distance: false },
        UncheckedFallback::NotRecovered => {
            OverlapOutcome::Unchecked { reason: unsettled.reason(), measure_distance: unsettled.misread.is_none() && !(ops.is_cancelled)() }
        }
    }
}

/// One checked intersection order's answer, measured and checked against the pair's bounds.
pub(crate) enum CheckedOrder {
    /// No shared part.
    Empty,
    /// A shared part within the bounds.
    Overlap(solidcraft_kernel::MassMeasure),
    /// A shared part that cannot be the pair's (why): the boolean misread this order.
    Misread(String),
    /// A shared part that could not be measured (why).
    Unmeasured(String),
    /// The boolean failed.
    Failed(solidcraft_kernel::KernelError),
}

/// What the two checked orders of [`run_both_orders`] settle.
pub(crate) enum BothOrders {
    Empty,
    Overlap(solidcraft_kernel::MassMeasure),
    Unmeasured(String),
    /// Cancelled between the orders (the first order's reason).
    Cancelled(String),
    /// Neither order gave an answer that can be trusted.
    Unsettled(UnsettledOrders),
}

/// Both checked orders failed or misread.
pub(crate) struct UnsettledOrders {
    /// The kernel error of each order that failed, `(a, b)` then `(b, a)`.
    pub(crate) errs: (Option<solidcraft_kernel::KernelError>, Option<solidcraft_kernel::KernelError>),
    /// Why the first misread order's part cannot be the pair's.
    pub(crate) misread: Option<String>,
}

impl UnsettledOrders {
    /// The reason reported when the pair stays unchecked: the misread first, as it says what went
    /// wrong, else the first kernel error.
    pub(crate) fn reason(&self) -> String {
        match (&self.misread, &self.errs) {
            (Some(why), _) => why.clone(),
            (None, (Some(e), _) | (None, Some(e))) => e.to_string(),
            (None, (None, None)) => "not checked: the boolean gave no answer for this pair".into(),
        }
    }
}

/// Runs the checked intersection in the order `(a, b)` (`checked(false)`), then `(b, a)` when the
/// first fails or misreads. A misread does not end the pair: the other order may read it right.
/// After a misread, an empty answer from the other order is not taken as clear (one opinion
/// against another), nor is a part `counts_after_misread` refuses (one the caller's bounds check
/// did not look at); the caller goes on with its other checks.
pub(crate) fn run_both_orders(
    checked: impl Fn(bool) -> CheckedOrder,
    counts_after_misread: impl Fn(&solidcraft_kernel::MassMeasure) -> bool,
    is_cancelled: impl Fn() -> bool,
) -> BothOrders {
    let mut misread = None;
    let first = match checked(false) {
        CheckedOrder::Empty => return BothOrders::Empty,
        CheckedOrder::Overlap(m) => return BothOrders::Overlap(m),
        CheckedOrder::Unmeasured(why) => return BothOrders::Unmeasured(why),
        CheckedOrder::Misread(why) => {
            misread = Some(why);
            None
        }
        CheckedOrder::Failed(e) => Some(e),
    };
    if is_cancelled() {
        return BothOrders::Cancelled(UnsettledOrders { errs: (first, None), misread }.reason());
    }
    let second = match checked(true) {
        CheckedOrder::Empty if misread.is_none() => return BothOrders::Empty,
        CheckedOrder::Overlap(m) if misread.is_none() || counts_after_misread(&m) => return BothOrders::Overlap(m),
        CheckedOrder::Unmeasured(why) if misread.is_none() => return BothOrders::Unmeasured(why),
        CheckedOrder::Empty | CheckedOrder::Overlap(_) | CheckedOrder::Unmeasured(_) => None,
        CheckedOrder::Misread(why) => {
            if misread.is_none() {
                misread = Some(why);
            }
            None
        }
        CheckedOrder::Failed(e) => Some(e),
    };
    BothOrders::Unsettled(UnsettledOrders { errs: (first, second), misread })
}

/// Outcome of [`fallback_unchecked_overlap`].
pub(crate) enum UncheckedFallback {
    /// Sanity-verified overlap measured under `Validation::Off`.
    Measured(solidcraft_kernel::MassMeasure),
    /// Neither order recovered a valid fallback overlap.
    NotRecovered,
    /// Cancelled before or during the fallback attempt.
    Cancelled,
}

/// Retries whichever operand order(s) failed solely because SMLib's `CheckLevel::All` refused the
/// temporary overlap solid (while both operands passed SMLib's check) under `Validation::Off`,
/// accepting the measurement only when `accept_unchecked_volume` holds and
/// [`unchecked_overlap_invalid`] certifies its volume, area, bounding box, and centroid. An order
/// without an error (`None`: it misread or answered empty) is not retried.
pub(crate) fn fallback_unchecked_overlap(
    a: &Body,
    b: &Body,
    errs: (Option<&solidcraft_kernel::KernelError>, Option<&solidcraft_kernel::KernelError>),
    measure: impl Fn(&Body) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    is_cancelled: impl Fn() -> bool,
) -> UncheckedFallback {
    try_unchecked_fallback(
        errs,
        |swapped| {
            let (first, second) = if swapped { (b, a) } else { (a, b) };
            solidcraft_kernel::validating(solidcraft_kernel::Validation::Off, || {
                solidcraft_kernel::boolean(first, second, solidcraft_kernel::BoolOp::Intersect)
            })
            .0
        },
        measure,
        accept_unchecked_volume,
        |m| unchecked_overlap_invalid(m, a, b),
        is_cancelled,
    )
}

/// Shared implementation of the sanity-checked unchecked-overlap fallback used by both
/// [`resolve_overlap_with`] and [`fallback_unchecked_overlap`].
fn try_unchecked_fallback<T>(
    (first_err, second_err): (Option<&solidcraft_kernel::KernelError>, Option<&solidcraft_kernel::KernelError>),
    run_unchecked: impl Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    measure: impl Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    check_unchecked_bounds: impl Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    is_cancelled: impl Fn() -> bool,
) -> UncheckedFallback {
    let recoverable = |e: Option<&solidcraft_kernel::KernelError>| e.is_some_and(solidcraft_kernel::is_result_only_check_refusal);
    let orders = [(false, recoverable(first_err)), (true, recoverable(second_err))];
    for (swapped, recoverable) in orders {
        if !recoverable {
            continue;
        }
        if is_cancelled() {
            return UncheckedFallback::Cancelled;
        }
        let unchecked = run_unchecked(swapped);
        if is_cancelled() {
            return UncheckedFallback::Cancelled;
        }
        if let Ok(Some(body)) = unchecked
            && let Ok(m) = measure(&body)
            && accept_unchecked_volume(m.volume)
            && check_unchecked_bounds(&m).is_none()
        {
            return UncheckedFallback::Measured(m);
        }
    }
    UncheckedFallback::NotRecovered
}

fn cached_mass(cache: &[MassSlot], idx: usize, body: &Body) -> Option<(f64, Aabb3)> {
    match cache.get(idx) {
        Some(slot) => *slot.get_or_init(|| solidcraft_kernel::measure_mass(body).ok().map(|m| (m.volume, m.bbox))),
        None => solidcraft_kernel::measure_mass(body).ok().map(|m| (m.volume, m.bbox)),
    }
}

/// [`impossible_overlap`] reusing per-body [`solidcraft_kernel::measure_mass`] results in `masses`.
pub(crate) fn impossible_overlap_cached(
    m: &solidcraft_kernel::MassMeasure,
    (a_idx, a): (usize, &Body),
    (b_idx, b): (usize, &Body),
    masses: &[MassSlot],
) -> Option<String> {
    let (va, ba) = cached_mass(masses, a_idx, a)?;
    let (vb, bb) = cached_mass(masses, b_idx, b)?;
    overlap_out_of_bounds(m.volume, &m.bbox, (va, &ba), (vb, &bb)).or_else(|| whole_body_overlap_contradicted(m.volume, m.centroid, (va, vb), a, b))
}

/// Why a shared part of `a` and `b` measured as `m` can't be theirs: a part shared by two bodies
/// is no bigger than the smaller one, lies inside both of their boxes, and — when it claims to
/// equal the entire smaller body — cannot have every sampled interior point of that body classify
/// strictly outside the other body. A boolean that misreads a pin seated in its bore or a disk
/// seated in a pocket can hand back a whole body (#21553); that is reported as not checked, never
/// as an overlap. `None`: the part fits (or a body can't be measured, and the overlap stands as
/// measured).
#[allow(dead_code)]
pub(crate) fn impossible_overlap(m: &solidcraft_kernel::MassMeasure, a: &Body, b: &Body) -> Option<String> {
    let (ma, mb) = (solidcraft_kernel::measure_mass(a).ok()?, solidcraft_kernel::measure_mass(b).ok()?);
    overlap_out_of_bounds(m.volume, &m.bbox, (ma.volume, &ma.bbox), (mb.volume, &mb.bbox))
        .or_else(|| whole_body_overlap_contradicted(m.volume, m.centroid, (ma.volume, mb.volume), a, b))
}

/// Strict sanity check for a temporary overlap measured without SMLib's `CheckLevel::All` gate.
/// Unlike [`impossible_overlap`], both operands must measure cleanly with finite positive volumes;
/// any failure or geometric bound violation returns `Some(reason)` so the caller rejects the
/// unchecked fallback and keeps the pair in `unchecked`.
fn unchecked_overlap_invalid(m: &solidcraft_kernel::MassMeasure, a: &Body, b: &Body) -> Option<String> {
    let (Ok(ma), Ok(mb)) = (solidcraft_kernel::measure_mass(a), solidcraft_kernel::measure_mass(b)) else {
        return Some("could not measure operands to verify unchecked overlap".into());
    };
    unchecked_overlap_out_of_bounds(m, (ma.volume, &ma.bbox), (mb.volume, &mb.bbox))
        .or_else(|| whole_body_overlap_contradicted(m.volume, m.centroid, (ma.volume, mb.volume), a, b))
}

/// How many of the smaller body's faces [`whole_body_overlap_contradicted`] probes under at most.
const WHOLE_BODY_PROBE_FACES: usize = 64;

/// Verifies a claimed whole-body overlap (`volume >= 0.999 * min(va, vb)`) via exact point
/// classification: if the boolean claims that essentially all of the smaller body sits inside the
/// other body, at least one point in the smaller body's material must not classify strictly
/// [`solidcraft_kernel::PointClass::Outside`] the enclosing body.
///
/// The points are the kernel's, one just under each face of the smaller body
/// ([`solidcraft_kernel::Body::material_points`]), so they lie in its material whatever its
/// shape: in the walls of a hollow tube, whose centre and box quarter points all fall in the hole.
/// For these input-body probes only `all_outside` refuses the overlap, because a single outside
/// probe under a tiny protrusion (such as a stem or chamfer tip clearing a plate) does not
/// contradict a genuine 99.99%+ overlap. When the overlap claims 99.99%+ of the smaller body, the
/// measured overlap's own `centroid` is also checked: if it lies strictly inside the smaller body
/// yet strictly outside the other body, the claimed whole-body overlap is refused. When no
/// material point can be sampled (or `material_points` fails), the pair is reported as not checked
/// rather than silently accepted.
fn whole_body_overlap_contradicted(volume: f64, centroid: cad_values::Vec3, (va, vb): (f64, f64), a: &Body, b: &Body) -> Option<String> {
    let smaller_vol = va.abs().min(vb.abs());
    if !smaller_vol.is_finite() || smaller_vol <= 0.0 || volume < smaller_vol * (1.0 - 1e-3) {
        return None;
    }
    let (inner, outer) = if va.abs() <= vb.abs() { (a, b) } else { (b, a) };
    if inner.is_mesh() || outer.is_mesh() || inner.is_surface() || outer.is_surface() {
        return None;
    }
    let interior = match inner.material_points(WHOLE_BODY_PROBE_FACES) {
        Ok(points) if !points.is_empty() => points,
        Ok(_) => {
            return Some(
                "not checked: the shared part equals the whole smaller body, yet no material point of the smaller body could be sampled to verify it"
                    .into(),
            );
        }
        Err(e) => {
            return Some(format!("not checked: the shared part equals the whole smaller body, and sampling its material points failed ({e})"));
        }
    };
    // A failed or cancelled classification leaves the claim unverified, like failed sampling above; no
    // exact body reaches this error in a test without a stub kernel.
    let outer_classes = match outer.classify_points(&interior) {
        Ok(classes) => classes,
        Err(e) => {
            return Some(format!(
                "not checked: the shared part equals the whole smaller body, and classifying its material points against the other body failed ({e})"
            ));
        }
    };
    let all_outside = outer_classes.iter().all(|&c| c == solidcraft_kernel::PointClass::Outside);
    let exact_whole_with_outside_centroid = !all_outside
        && volume >= smaller_vol * (1.0 - 1e-4)
        && centroid.is_finite()
        && inner.classify_point(centroid).ok() == Some(solidcraft_kernel::PointClass::Inside)
        && outer.classify_point(centroid).ok() == Some(solidcraft_kernel::PointClass::Outside);
    if all_outside || exact_whole_with_outside_centroid {
        return Some(
            "not checked: the shared part equals the whole smaller body, yet its interior points classify outside the other body; the boolean misread this pair"
                .into(),
        );
    }
    None
}

/// [`unchecked_overlap_invalid`] on the measured numbers.
fn unchecked_overlap_out_of_bounds(m: &solidcraft_kernel::MassMeasure, (va, ba): (f64, &Aabb3), (vb, bb): (f64, &Aabb3)) -> Option<String> {
    if !m.volume.is_finite() || m.volume <= 0.0 {
        return Some("unchecked overlap has non-positive or non-finite volume".into());
    }
    if !m.area.is_finite() || m.area <= 0.0 {
        return Some("unchecked overlap has non-positive or non-finite area".into());
    }
    if m.bbox.is_empty() || !m.bbox.min.is_finite() || !m.bbox.max.is_finite() {
        return Some("unchecked overlap has an empty or non-finite bounding box".into());
    }
    if !m.centroid.is_finite() {
        return Some("unchecked overlap has a non-finite centroid".into());
    }
    if !va.is_finite() || va <= 0.0 || !vb.is_finite() || vb <= 0.0 {
        return Some("operand volume is non-positive or non-finite".into());
    }
    if ba.is_empty() || !ba.min.is_finite() || !ba.max.is_finite() || bb.is_empty() || !bb.min.is_finite() || !bb.max.is_finite() {
        return Some("operand bounding box is empty or non-finite".into());
    }
    // Each bound scales its slack to the measurement it compares rather than the larger operand's
    // diagonal, so a small body paired with a large one cannot pass a corrupted volume or box.
    let volume = m.volume;
    let min_vol = va.min(vb);
    if volume > min_vol * (1.0 + 1e-6) + 1e-12 {
        return Some(format!(
            "not checked: the shared part measured {volume:.3} mm³, more than the smaller body's {min_vol:.3} mm³; the boolean misread this pair"
        ));
    }
    let inter_box = ba.intersection(bb);
    let inter_tol = inter_box.diagonal() * 1e-6 + 1e-9;
    let allowed_box = inter_box.inflated(inter_tol);
    if inter_box.is_empty() || !allowed_box.contains(m.bbox.min) || !allowed_box.contains(m.bbox.max) {
        return Some("not checked: the shared part reaches outside where the two bodies' boxes overlap; the boolean misread this pair".into());
    }
    // A positive-density solid's volume cannot exceed its own bounding box's volume.
    let d = m.bbox.size();
    let box_vol = d.x * d.y * d.z;
    if !box_vol.is_finite() || volume > box_vol * (1.0 + 1e-6) + 1e-12 {
        return Some(format!("not checked: the shared part measured {volume:.3} mm³, more than its own bounding box's {box_vol:.3} mm³"));
    }
    // A positive-density solid's centroid always lies inside its own bounding box.
    let bbox_tol = m.bbox.diagonal() * 1e-6 + 1e-9;
    if !m.bbox.inflated(bbox_tol).contains(m.centroid) {
        return Some("not checked: the shared part's centroid lies outside its own bounding box".into());
    }
    None
}

/// [`impossible_overlap`] on the measured numbers.
fn overlap_out_of_bounds(volume: f64, bbox: &Aabb3, (va, ba): (f64, &Aabb3), (vb, bb): (f64, &Aabb3)) -> Option<String> {
    let smaller = va.abs().min(vb.abs());
    let size = ba.diagonal().max(bb.diagonal()).max(1.0);
    if volume > smaller * (1.0 + 1e-6) + 1e-9 * size.det_powi(3) {
        return Some(format!(
            "not checked: the shared part measured {volume:.3} mm³, more than the smaller body's {smaller:.3} mm³; the boolean misread this pair"
        ));
    }
    let tol = 1e-6 * size;
    let axes = [
        (bbox.min.x, bbox.max.x, ba.min.x.max(bb.min.x), ba.max.x.min(bb.max.x)),
        (bbox.min.y, bbox.max.y, ba.min.y.max(bb.min.y), ba.max.y.min(bb.max.y)),
        (bbox.min.z, bbox.max.z, ba.min.z.max(bb.min.z), ba.max.z.min(bb.max.z)),
    ];
    if !axes.iter().all(|&(min, max, low, high)| min >= low - tol && max <= high + tol) {
        return Some("not checked: the shared part reaches outside where the two bodies' boxes overlap; the boolean misread this pair".into());
    }
    None
}

/// Each job's answer (in pair order, with the pair's names; `None`: not finished within
/// `budget`) and how many worker threads ran them (0: this thread did).
fn run_jobs(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<((String, String), Option<Done>)>, usize) {
    let mut order: Vec<(usize, usize, (String, String))> = jobs.iter().enumerate().map(|(k, j)| (j.pair, k, j.names.clone())).collect();
    order.sort_unstable_by_key(|o| o.0);
    let (mut results, threads) = run_ordered(jobs, masses, budget);
    let out = order.into_iter().map(|(_, k, names)| (names, results.get_mut(k).and_then(Option::take))).collect();
    (out, threads)
}

/// Each job's answer in job order, and the threads used. On desktop the jobs run on worker
/// threads of their own, which the call does not wait for once `budget` is spent: a pair still
/// running then finishes in the background and is dropped (a kernel boolean can't be stopped
/// part way).
#[cfg(not(target_arch = "wasm32"))]
fn run_ordered(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<Option<Done>>, usize) {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    let n = jobs.len();
    let mut out: Vec<Option<Done>> = std::iter::repeat_with(|| None).take(n).collect();
    if n == 0 || budget.is_zero() {
        return (out, 0);
    }
    let deadline = web_time::Instant::now() + budget;
    // The workers outlive the call when the budget runs out, so they own what they work on.
    let jobs = Arc::new(jobs);
    let next = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<(usize, Done)>();
    let want = std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(n).max(1);
    let mut threads = 0;
    for _ in 0..want {
        let (jobs, masses, next, stop, tx) = (jobs.clone(), masses.clone(), next.clone(), stop.clone(), tx.clone());
        let spawned = solidcraft_kernel::kernel_thread("solidcraft-interference").spawn(move || {
            let should_stop = || stop.load(Ordering::Relaxed) || web_time::Instant::now() >= deadline;
            while !should_stop() {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(k) else { break };
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(job, &masses, should_stop))).unwrap_or_else(|_| Done {
                    outcome: Outcome::Unchecked("internal error while checking this pair".into()),
                    ms: 0.0,
                    kernel: KernelTimes::default(),
                });
                if tx.send((k, done)).is_err() {
                    break;
                }
            }
        });
        if spawned.is_ok() {
            threads += 1;
        }
    }
    drop(tx);
    if threads == 0 {
        // No thread could be started: one pair after another here.
        return (run_here(&jobs, &masses, deadline), 0);
    }
    let mut received = 0;
    while received < n {
        let left = deadline.saturating_duration_since(web_time::Instant::now());
        match rx.recv_timeout(left) {
            Ok((k, done)) => {
                if let Some(slot) = out.get_mut(k) {
                    *slot = Some(done);
                }
                received += 1;
            }
            // Out of time, or every worker gone (none is left with work then).
            Err(_) => break,
        }
    }
    stop.store(true, Ordering::Relaxed);
    (out, threads)
}

/// The browser has no threads: one pair after another, none started once the budget is spent.
#[cfg(target_arch = "wasm32")]
fn run_ordered(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<Option<Done>>, usize) {
    (run_here(&jobs, &masses, web_time::Instant::now() + budget), 0)
}

/// The jobs one after another on this thread, none started past `deadline`.
fn run_here(jobs: &[Job], masses: &[MassSlot], deadline: web_time::Instant) -> Vec<Option<Done>> {
    let expired = || web_time::Instant::now() >= deadline;
    jobs.iter().map(|job| (!expired()).then(|| check(job, masses, expired))).collect()
}

#[cfg(test)]
#[path = "interference_tests.rs"]
mod tests;

/// One side of an `exclude_pairs` pair or a saved intended contact: a body by its world name, or
/// every body under an occurrence.
use solidcraft_doc::motion::ContactSide as Side;

/// Most pairs `exclude_pairs` may list.
const MAX_EXCLUDED: usize = 10_000;

/// A pair of `exclude_pairs`. With a reason (`[a, b, reason]`) the overlap is declared intended:
/// the session keeps it ([`Session::declare_overlaps`]), later checks call it intended and a
/// step's delta (`crate::step_delta`) leaves it out.
#[derive(Clone, Debug)]
pub(crate) struct DeclaredOverlap {
    a: Side,
    b: Side,
    reason: Option<String>,
}

impl DeclaredOverlap {
    fn same_pair(&self, other: &DeclaredOverlap) -> bool {
        (self.a == other.a && self.b == other.b) || (self.a == other.b && self.b == other.a)
    }
}

impl Session {
    /// Keep `declared` (pairs with a reason) as intended overlaps for the rest of the session; a
    /// pair declared again takes its new reason. Opening or starting a design forgets them.
    fn declare_overlaps(&mut self, declared: Vec<DeclaredOverlap>) {
        for d in declared {
            self.declared_overlaps.retain(|old| !old.same_pair(&d));
            self.declared_overlaps.push(d);
        }
    }
}

/// Why an overlap is meant to be there, from what the design already says:
/// - it was declared intended with a reason (`exclude_pairs: [[a, b, reason]]`);
/// - a Combine feature takes both bodies (as its target and a tool, or two tools), wherever it
///   stands in the timeline, so the overlap is the one it joins, cuts or keeps;
/// - it is a threaded part in a tapped hole of its own thread (`thread_engagement`).
///
/// The design has no other press fit to read: a joint holds no fit or interference allowance.
struct Intents<'a> {
    st: &'a solidcraft_doc::ModelState,
    threads: super::thread_engagement::ThreadIndex<'a>,
    combines: Vec<(&'a str, Vec<&'a str>)>,
    declared: Declared<'a>,
}

/// The pairs declared intended: for this session (`exclude_pairs` with a reason), and saved in
/// the design (`assembly.intended_contact.add`, #32248). A pair declared for the session counts
/// over the same pair saved.
///
/// Both are indexed by their pair of sides, so a lookup costs a few hash probes (a body's own
/// side and one per occurrence it is placed through) however many pairs are declared: a check
/// can ask for a great many pairs (#32248 review).
pub(super) struct Declared<'a> {
    /// The session's pairs with a reason, by both orders of their sides: the reason and the
    /// declaration's place in the list (a later one counts first).
    session: HashMap<(Side, Side), (usize, &'a str)>,
    /// The saved pairs, by both orders of their sides: the first saved counts.
    saved: HashMap<(Side, Side), (usize, &'a solidcraft_doc::motion::IntendedContact)>,
    /// The saved pairs still to be dealt with (`assembly.clash_review.set`, #39281), by both
    /// orders of their sides: such a pair is not intended by a contact that covers more.
    undone: HashMap<(Side, Side), &'a ClashDecision>,
    paths: HashMap<String, Vec<u64>>,
}

/// What the design says was decided about a pair of bodies.
pub(super) struct Decided<'a> {
    pub state: Decision,
    pub reason: Option<&'a str>,
    /// The two sides it was decided for.
    pub sides: (&'a Side, &'a Side),
    /// The intended contact, for an accepted pair.
    contact: Option<&'a solidcraft_doc::motion::IntendedContact>,
}

/// Why a pair of bodies is intended.
pub(super) struct Declaration<'a> {
    /// The reason that counts: the session's when the pair is declared for the session.
    pub reason: &'a str,
    /// The saved contact that covers the pair, whether or not the session declares it too.
    pub saved: Option<&'a solidcraft_doc::motion::IntendedContact>,
    /// Declared for this session (`exclude_pairs` with a reason), whose reason counts first.
    pub session: bool,
}

impl<'a> Declared<'a> {
    pub(super) fn new(s: &'a Session) -> Self {
        let (declared, contacts) = (s.declared_overlaps.as_slice(), s.doc.assembly.intended_contacts.as_slice());
        let by_occurrence = |a: &Side, b: &Side| matches!((a, b), (Side::Occurrence(_), _) | (_, Side::Occurrence(_)));
        // Where each body sits, only for a pair declared by occurrence.
        let decisions = s.doc.assembly.clash_review.decisions.as_slice();
        let paths = if declared.iter().any(|d| by_occurrence(&d.a, &d.b))
            || contacts.iter().any(|c| by_occurrence(&c.a, &c.b))
            || decisions.iter().any(|d| by_occurrence(&d.a, &d.b))
        {
            s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect()
        } else {
            HashMap::new()
        };
        let mut session = HashMap::new();
        for (i, d) in declared.iter().enumerate() {
            if let Some(reason) = d.reason.as_deref() {
                session.insert((d.a.clone(), d.b.clone()), (i, reason));
                session.insert((d.b.clone(), d.a.clone()), (i, reason));
            }
        }
        let mut saved = HashMap::new();
        for (i, c) in contacts.iter().enumerate() {
            saved.entry((c.a.clone(), c.b.clone())).or_insert((i, c));
            saved.entry((c.b.clone(), c.a.clone())).or_insert((i, c));
        }
        let undone = decisions.iter().flat_map(|d| [((d.a.clone(), d.b.clone()), d), ((d.b.clone(), d.a.clone()), d)]).collect();
        Declared { session, saved, undone, paths }
    }

    /// The sides that mean the body named `name`: the body itself and each occurrence it is
    /// placed through.
    fn sides_of(&self, name: &str) -> Vec<Side> {
        std::iter::once(Side::Body(name.to_string())).chain(self.paths.get(name).into_iter().flatten().map(|o| Side::Occurrence(*o))).collect()
    }

    /// The reason the pair of bodies `a` and `b` was declared intended with; `None`: it was not.
    pub(super) fn reason(&self, a: &str, b: &str) -> Option<&'a str> {
        self.declaration(a, b, false).map(|d| d.reason)
    }

    /// Why the pair of bodies `a` and `b` was declared intended, and the saved contact that
    /// covers it; `None`: it was not declared. Of several saved contacts that cover it, the first
    /// saved; in a check that is `reviewed`, the one its decision is ([`Self::decided`]).
    pub(super) fn declaration(&self, a: &str, b: &str, reviewed: bool) -> Option<Declaration<'a>> {
        if self.session.is_empty() && self.saved.is_empty() {
            return None;
        }
        let (sa, sb) = (self.sides_of(a), self.sides_of(b));
        let pairs = || sa.iter().flat_map(|x| sb.iter().map(move |y| (x.clone(), y.clone())));
        let session = pairs().filter_map(|k| self.session.get(&k)).max_by_key(|(i, _)| *i).map(|&(_, reason)| reason);
        let decided = self.decided(&sa, &sb).and_then(|d| d.contact);
        let first = || pairs().filter_map(|k| self.saved.get(&k)).min_by_key(|(i, _)| *i).map(|&(_, contact)| contact);
        let saved = if reviewed { decided } else { decided.and_then(|_| first()) };
        let reason = session.or_else(|| saved.map(|c| c.reason.as_str()))?;
        Some(Declaration { reason, saved, session: session.is_some() })
    }

    /// What was decided about the pair of bodies that `sa` and `sb` mean (as [`Self::sides_of`]).
    /// The one for the bodies themselves counts over the one for an occurrence of them; of a contact
    /// and a pair to deal with that are as narrow, the one to deal with, and of two contacts the
    /// first saved.
    pub(super) fn decided(&self, sa: &[Side], sb: &[Side]) -> Option<Decided<'a>> {
        let pairs = || sa.iter().flat_map(|x| sb.iter().map(move |y| (x.clone(), y.clone())));
        let broad = |k: &(Side, Side)| [&k.0, &k.1].into_iter().filter(|x| matches!(x, Side::Occurrence(_))).count();
        let undone = pairs().filter_map(|k| self.undone.get(&k).map(|d| (broad(&k), *d))).min_by_key(|(n, _)| *n);
        let contact = pairs().filter_map(|k| self.saved.get(&k).map(|&(i, c)| (broad(&k), i, c))).min_by_key(|&(n, i, _)| (n, i));
        if let Some((n, d)) = undone
            && contact.is_none_or(|(m, ..)| n <= m)
        {
            return Some(Decided { state: d.state.into(), reason: d.reason.as_deref(), sides: (&d.a, &d.b), contact: None });
        }
        let (.., contact) = contact?;
        Some(Decided { state: Decision::Accepted, reason: Some(contact.reason.as_str()), sides: (&contact.a, &contact.b), contact: Some(contact) })
    }
}

impl<'a> Intents<'a> {
    fn new(s: &'a Session, st: &'a solidcraft_doc::ModelState) -> Self {
        let combines = s
            .doc
            .features
            .iter()
            .filter(|f| !f.suppressed)
            .filter_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Combine { target, tools, .. } => {
                    Some((f.name.as_str(), std::iter::once(target).chain(tools).map(|n| n.as_ref()).collect()))
                }
                _ => None,
            })
            .collect();
        Intents { st, threads: super::thread_engagement::ThreadIndex::new(st), combines, declared: Declared::new(s) }
    }

    /// Why the overlap of `a` and `b` is meant to be there; `None`: it is not.
    fn why(&self, a: &str, b: &str) -> Option<String> {
        if let Some(reason) = self.declared.reason(a, b) {
            return Some(format!("declared ({reason})"));
        }
        let na: [&str; 2] = [a, self.st.body(a).map_or(a, |x| x.definition_name())];
        let nb: [&str; 2] = [b, self.st.body(b).map_or(b, |x| x.definition_name())];
        if let Some((feature, _)) =
            self.combines.iter().find(|(_, bodies)| bodies.iter().any(|x| na.contains(x)) && bodies.iter().any(|x| nb.contains(x)))
        {
            return Some(format!("combined by {feature}"));
        }
        self.threads.engagement(a, b).map(|e| format!("thread engagement ({})", e.designation))
    }
}

/// An overlap's `intent`: `unintended`, or `intended: ` and why.
fn intent_text(why: Option<&str>) -> String {
    match why {
        None => "unintended".to_string(),
        Some(w) => format!("intended: {w}"),
    }
}

/// A side of a declared pair as given in `key`: a body's world name, or an occurrence's id or name.
pub(super) fn side_of(s: &Session, st: &solidcraft_doc::ModelState, v: &Value, key: &str, cmd: &str) -> Result<Side> {
    if let Some(n) = v.as_str()
        && st.body(n).is_some()
    {
        return Ok(Side::Body(n.to_string()));
    }
    match super::joints::occurrence_id(s, Some(v), cmd) {
        Ok(0) => Err(bad(cmd, "the root is not an occurrence")),
        Ok(id) => Ok(Side::Occurrence(id)),
        Err(_) => Err(bad(cmd, format!("`{key}`: {v} is neither a body nor an occurrence"))),
    }
}

/// `exclude_pairs`: `[[a, b]…]`, each a body's world name or an occurrence's id or name (#5963),
/// and a reason after them when the overlap is intended (`[a, b, reason]`).
fn excluded_pairs(s: &Session, p: &Value, st: &solidcraft_doc::ModelState, cmd: &str) -> Result<Vec<DeclaredOverlap>> {
    let list = match p.get("exclude_pairs") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) if list.len() <= MAX_EXCLUDED => list,
        Some(Value::Array(_)) => return Err(bad(cmd, format!("`exclude_pairs` lists more than {MAX_EXCLUDED} pairs"))),
        Some(_) => return Err(bad(cmd, "`exclude_pairs` must list pairs: [[a, b]…] or [[a, b, reason]…]")),
    };
    let side = |v: &Value| side_of(s, st, v, "exclude_pairs", cmd);
    list.iter()
        .map(|pair| match pair.as_array().map(Vec::as_slice) {
            Some([a, b]) => Ok(DeclaredOverlap { a: side(a)?, b: side(b)?, reason: None }),
            Some([a, b, Value::String(reason)]) if !reason.trim().is_empty() => {
                Ok(DeclaredOverlap { a: side(a)?, b: side(b)?, reason: Some(reason.trim().to_string()) })
            }
            _ => Err(bad(cmd, "each of `exclude_pairs` is a pair, [a, b], or a pair and why it may overlap, [a, b, reason]")),
        })
        .collect()
}
