//! `inspect.interference` keeps the pairs it answered ([`super::PairCache`], #28209): a call after
//! one that answered a pair answers it as checking it again would, without the pair's contact
//! test or boolean. The handler as it was before the cache is kept here as the reference, and
//! every reply is compared with its reply, timings aside.
//!
//! Bench: `cargo test -p solidcraft-engine --lib cmd::interference::pair_cache_tests -- --ignored --nocapture`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Aabb3;
use solidcraft_kernel::profile::KernelTimes;

use super::{
    Answer, DEFAULT_BUDGET_S, Job, MAX_BUDGET_S, MAX_CACHED, MAX_INTERFERENCE_PAIRS, MESH_NOT_CHECKED, MassSlot, OPEN_BODY_NOT_CHECKED, Outcome,
    SLOWEST, Side, excluded_pairs, round_ms, run_jobs,
};
use crate::params::{bad, num, string_list};
use crate::schema::clearance::Unchecked;
use crate::schema::interference::{InterferenceResult, PairTime, PlacedOverlap, PlacedUnchecked};
use crate::{Result, Session};

/// `inspect.interference` as it was before [`super::PairCache`] (the reference): every pair's
/// contact test and boolean on every call.
fn old_interference(s: &mut Session, p: &Value) -> Result<Value> {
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
    let want = string_list(cmd, p, "bodies")?;
    // `against`, as in inspect.clearance: only pairs with one body in `bodies` and the other
    // here. Absent or `null`: every pair of `bodies`. An empty list pairs nothing.
    let against = if p.get("against").is_none_or(Value::is_null) { None } else { Some(string_list(cmd, p, "against")?) };
    let skip = crate::cmd::clearance::read_skip_within(p, cmd)?;
    let use_envelopes = crate::cmd::envelopes::use_envelopes(p, cmd)?;
    let ignore_engaged = crate::cmd::thread_engagement::ignore_requested(p, cmd)?;
    let st = s.world_state()?;
    // A name that is no body is refused, as inspect.clearance refuses it. Dropped, a misspelled
    // body was never checked and the answer read as no interference (#9740).
    if let Some(n) = want.iter().chain(against.iter().flatten()).find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, crate::cmd::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    // Component envelopes are left out unless named; with `envelopes`, each stands in for the
    // bodies inside it, a body named inside one meaning it.
    let envelopes = crate::cmd::envelopes::Envelopes::of(s, &st);
    let stand = |names: Vec<String>| -> Vec<String> {
        if use_envelopes { names.iter().map(|n| envelopes.standing_in(n).to_string()).collect() } else { names }
    };
    let want: Vec<String> = stand(want);
    let against: Option<Vec<String>> = against.map(stand);
    let in_against = |name: &String| against.as_ref().is_some_and(|a| a.contains(name));
    // Without `bodies`, every body but those in `against`; a body named in both is in both.
    let is_subject = |name: &String| {
        if want.is_empty() { envelopes.by_default(name, use_envelopes) && !in_against(name) } else { want.contains(name) }
    };
    let taken = |name: &String| is_subject(name) || in_against(name);
    let (meshes_left, bodies): (Vec<&solidcraft_doc::ModelBody>, Vec<&solidcraft_doc::ModelBody>) =
        st.bodies.iter().filter(|b| taken(&b.name)).partition(|b| b.body.is_mesh());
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
        paired && crate::cmd::clearance::skip_keeps_pair(skip, path_of(&a.name), path_of(&b.name))
    };
    // The cap counts only the pairs in scope.
    let (pairs, skipped) = crate::cmd::joints::overlapping_pairs_where(&boxes, MAX_INTERFERENCE_PAIRS, |i, j| in_scope(&(i, j)));
    let excluded = excluded_pairs(s, p, &st, cmd)?;
    // With `envelopes`, a body named in a pair means the envelope standing in for it.
    let matches = |side: &Side, name: &str| match side {
        Side::Body(n) => n == name || (use_envelopes && envelopes.standing_in(n) == name),
        Side::Occurrence(o) => path_of(name).contains(o),
    };
    let left_out = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return false };
        // An envelope around the other body is no finding.
        envelopes.encloses(&a.name, &b.name)
            || excluded.iter().any(|(x, y)| (matches(x, &a.name) && matches(y, &b.name)) || (matches(x, &b.name) && matches(y, &a.name)))
    };
    let before = pairs.len();
    let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !left_out(i, j)).collect();
    let pairs_excluded = before - pairs.len();
    let place = |name: &str| crate::cmd::motion::part_place(&s.doc, path_of(name));
    let placed = |u: Unchecked| PlacedUnchecked { a_part: place(&u.a), b_part: u.b.as_deref().map(place), unchecked: u };

    // Then prune by contact: pairs whose boundaries stay apart and neither encloses the other
    // are clear without a boolean.
    let need_exact = solidcraft_kernel::map_with_local_pools(&pairs, usize::MAX, |&(i, j)| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else {
            return Ok(true);
        };
        if solidcraft_kernel::apart(&a.body, &b.body).unwrap_or(false) {
            return Ok(false);
        }
        a.body.meets(&b.body)
    });
    let mut jobs = Vec::new();
    let mut cleared = 0usize;
    // Pairs with an open body (a surface body, an open shell): the intersection of solids
    // measures a volume, which such a body does not enclose, so an empty result proves nothing.
    let mut open_pairs: Vec<(String, String)> = Vec::new();
    for (k, (&(i, j), exact)) in pairs.iter().zip(need_exact).enumerate() {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { continue };
        if a.is_surface() || b.is_surface() {
            // Only a pair the exact contact test says does not meet (no triangle contact, no
            // containment either way) is clear.
            if matches!(exact, Ok(false)) {
                cleared += 1;
            } else {
                open_pairs.push((a.name.clone(), b.name.clone()));
            }
            continue;
        }
        if !exact.unwrap_or(true) {
            cleared += 1;
            continue;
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
    let intersected = jobs.len();
    jobs.sort_by(|x, y| y.cost.cmp(&x.cost).then(x.pair.cmp(&y.pair)));

    let masses: Arc<[MassSlot]> = (0..bodies.len()).map(|_| OnceLock::new()).collect();
    let left = budget.saturating_sub(started.elapsed());
    let waited = web_time::Instant::now();
    let (done, threads) = run_jobs(jobs, masses, left);
    let waited_ms = waited.elapsed().as_secs_f64() * 1000.0;

    // Mesh bodies are not intersected: say so, rather than let `count: 0` read as "no overlap".
    let mut unchecked: Vec<PlacedUnchecked> = meshes_left
        .iter()
        .map(|b| placed(Unchecked { a: b.name.clone(), b: None, reason: MESH_NOT_CHECKED.to_string(), distance_mm: None, exact: None }))
        .collect();
    for (a, b) in open_pairs {
        unchecked.push(placed(Unchecked { a, b: Some(b), reason: OPEN_BODY_NOT_CHECKED.to_string(), distance_mm: None, exact: None }));
    }
    let (mut hits, mut timed) = (Vec::new(), Vec::new());
    let (mut not_checked, mut boolean_ms, mut tessellate_ms) = (0usize, 0.0, 0.0);
    for ((a, b), d) in done {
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
        boolean_ms += d.kernel.boolean_ms;
        tessellate_ms += d.kernel.tessellate_ms;
        let time = PairTime {
            a: a.clone(),
            b: b.clone(),
            ms: round_ms(d.ms),
            boolean_ms: round_ms(d.kernel.boolean_ms),
            tessellate_ms: round_ms(d.kernel.tessellate_ms),
        };
        timed.push((d.ms, time));
        match d.outcome {
            Outcome::Hit(overlap) => hits.push(PlacedOverlap { a_part: place(&overlap.a), b_part: place(&overlap.b), overlap }),
            Outcome::Clear => {}
            Outcome::Unchecked(reason) => unchecked.push(placed(Unchecked { a, b: Some(b), reason, distance_mm: None, exact: None })),
        }
    }
    // A timing profile of the command (`--profile`) counts the kernel time the workers spent,
    // shared out over the time this thread waited for them (on the calling thread it is counted
    // already).
    if threads > 0 && boolean_ms + tessellate_ms > 0.0 {
        let share = (waited_ms / (boolean_ms + tessellate_ms)).min(1.0);
        solidcraft_kernel::profile::credit(KernelTimes { boolean_ms: boolean_ms * share, tessellate_ms: tessellate_ms * share });
    }
    timed.sort_by(|x, y| y.0.total_cmp(&x.0));
    let slowest: Vec<PairTime> = timed.into_iter().take(SLOWEST).map(|t| t.1).collect();
    // A threaded part in a tapped hole of its own thread is told apart (and left out when asked).
    let mut thread_engagements = Vec::new();
    let hits = crate::cmd::thread_engagement::ThreadIndex::new(&st.threads).sift(
        hits,
        |h| (h.overlap.a.as_str(), h.overlap.b.as_str()),
        ignore_engaged,
        &mut thread_engagements,
    );
    let reply = InterferenceResult {
        count: hits.len(),
        thread_engagements,
        interferences: hits,
        // With `against`, the bodies of `bodies` that were solid, as inspect.clearance counts.
        checked: if against.is_some() { roles.iter().filter(|r| r.0).count() } else { bodies.len() },
        unchecked,
        truncated: skipped > 0,
        skipped_pairs: skipped,
        pairs_candidate: pairs.len(),
        pairs_cleared: cleared,
        pairs_intersected: intersected,
        pairs_not_checked: not_checked,
        pairs_excluded,
        budget_s,
        budget_exceeded: not_checked > 0,
        threads,
        boolean_ms: round_ms(boolean_ms),
        tessellate_ms: round_ms(tessellate_ms),
        slowest,
        ms: round_ms(started.elapsed().as_secs_f64() * 1000.0),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The handler with the cache.
fn now(s: &mut Session, p: &Value) -> Value {
    match super::interference(s, p) {
        Ok(v) => v,
        Err(e) => panic!("{p}: {e}"),
    }
}

/// The handler before the cache.
fn old(s: &mut Session, p: &Value) -> Value {
    match old_interference(s, p) {
        Ok(v) => v,
        Err(e) => panic!("{p}: {e}"),
    }
}

/// The reply without what timing decides (how long things took and the threads the checks ran
/// on: a pair taken from the cache took no time), as text, so numbers compare to the bit.
fn answer(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["ms", "boolean_ms", "tessellate_ms", "slowest", "threads"] {
            o.remove(k);
        }
    }
    v.to_string()
}

/// The contact tests and exact checks the session's calls started so far.
fn work(s: &Session) -> (usize, usize) {
    s.interference_cache.lock().map(|c| c.work).unwrap_or_default()
}

/// The answers the session keeps.
fn kept(s: &Session) -> usize {
    s.interference_cache.lock().map(|c| c.answers.len()).unwrap_or_default()
}

/// What `p` costs on a call: the contact tests and exact checks it starts.
fn cost(s: &mut Session, p: &Value) -> (Value, (usize, usize)) {
    let before = work(s);
    let v = now(s, p);
    let after = work(s);
    (v, (after.0 - before.0, after.1 - before.1))
}

/// The cached handler answers `p` twice as the old one answers it once; the work of each call.
fn same_twice(s: &mut Session, p: &Value) -> ((usize, usize), (usize, usize)) {
    let (first, cold) = cost(s, p);
    let reference = old(s, p);
    let (again, warm) = cost(s, p);
    assert_eq!(answer(&first), answer(&reference), "{p}: first call");
    assert_eq!(answer(&again), answer(&reference), "{p}: repeated call");
    (cold, warm)
}

fn cube(s: &mut Session, name: &str, size: f64, corner: [f64; 3]) {
    run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "operation": "new", "body_name": name}));
}

/// Two pairs that share volume (A and B 500 mm³, B and C 300 mm³) and two cylinders whose boxes
/// overlap but which stay apart (cleared by their contact test).
fn three_cubes_and_two_cylinders() -> Session {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [5.0, 0.0, 0.0]);
    cube(&mut s, "C", 10.0, [12.0, 0.0, 0.0]);
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [100, 0, 0], "operation": "new", "body_name": "C1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [109, 9, 0], "operation": "new", "body_name": "C2"}));
    s
}

/// A fixed-seed generator (xorshift64*): every run builds the same scenes.
struct Rng(u64);

impl Rng {
    fn draw(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Whole millimetres in `lo..=hi`, so faces of different bodies meet exactly now and then.
    fn mm(&mut self, lo: u64, hi: u64) -> f64 {
        (lo + self.draw() % (hi - lo + 1)) as f64
    }
}

/// `n` boxes, cylinders and spheres `B0`, `B1`… placed at random in a `span` × `span` × `span / 2`
/// region: pairs that overlap, touch, nest, or only have boxes that meet.
fn scene(seed: u64, n: usize, span: u64) -> Session {
    let mut rng = Rng(seed);
    let mut s = Session::default();
    for k in 0..n {
        let name = format!("B{k}");
        let at = [rng.mm(0, span), rng.mm(0, span), rng.mm(0, span / 2)];
        let (a, b, c) = (rng.mm(3, 14), rng.mm(3, 14), rng.mm(3, 14));
        match rng.draw() % 3 {
            0 => run(&mut s, "solid.box", json!({"length": a, "width": b, "height": c, "corner": at, "operation": "new", "body_name": name})),
            1 => run(&mut s, "solid.cylinder", json!({"radius": a / 2.0, "height": c, "base": at, "operation": "new", "body_name": name})),
            _ => run(&mut s, "solid.sphere", json!({"radius": a / 2.0, "center": at, "operation": "new", "body_name": name})),
        };
    }
    s
}

/// On random scenes, every call, first or repeated, with or without `bodies`, `against` and
/// `exclude_pairs`, answers as the old handler does; a repeated call starts no exact check it
/// answered before. A body moved or renamed is answered afresh where it stands, by its name.
#[test]
fn random_scenes_answer_as_the_old_handler_does() {
    for seed in [0x5EED_0001_u64, 0x5EED_0002] {
        let mut s = scene(seed, 10, 36);
        let calls = [
            json!({}),
            json!({"bodies": ["B0", "B1", "B2", "B3", "B4", "B5"]}),
            json!({"bodies": ["B0", "B1", "B2"], "against": ["B3", "B4", "B5", "B6", "B7"]}),
            json!({"exclude_pairs": [["B0", "B1"], ["B2", "B3"]], "against": []}),
        ];
        for p in &calls {
            let ((_, checks), (_, again)) = same_twice(&mut s, p);
            assert!(again <= checks, "{seed:x} {p}: {again} checks on a repeated call, {checks} on the first");
        }
        run(&mut s, "solid.move", json!({"bodies": ["B3"], "translate": [1.5, -2, 0.5]}));
        same_twice(&mut s, &json!({}));
        run(&mut s, "body.rename", json!({"body": "B0", "name": "Renamed"}));
        same_twice(&mut s, &json!({}));
        same_twice(&mut s, &json!({"bodies": ["Renamed", "B1", "B2", "B3"]}));
    }
}

/// The plain case: the first call tests 3 pairs' contact and intersects 2; the next starts
/// neither a contact test nor a boolean, and says the same, `pairs_intersected` included.
#[test]
fn a_repeated_call_runs_no_contact_test_and_no_boolean() {
    let mut s = three_cubes_and_two_cylinders();
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (3, 2));
    assert_eq!(warm, (0, 0));
    let v = now(&mut s, &json!({}));
    assert_eq!(
        (&v["count"], &v["pairs_candidate"], &v["pairs_cleared"], &v["pairs_intersected"]),
        (&json!(2), &json!(3), &json!(1), &json!(2)),
        "{v}"
    );
    assert_eq!(kept(&s), 3);
}

/// A 4 × 4 grid of 10 mm cubes 8 mm apart, each overlapping its eight neighbours: 42 pairs. A
/// repeated call starts none of their 42 contact tests and none of their 42 booleans.
#[test]
fn the_work_of_a_repeated_call_falls_by_a_large_factor() {
    let mut s = Session::default();
    for k in 0u32..16 {
        cube(&mut s, &format!("G{k}"), 10.0, [8.0 * f64::from(k % 4), 8.0 * f64::from(k / 4), 0.0]);
    }
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (42, 42));
    assert_eq!(warm, (0, 0));
}

/// Pairs the time budget left are never kept: the next call checks them. The contact test that
/// cleared a pair is complete, and kept.
#[test]
fn pairs_the_budget_left_are_checked_next_time() {
    let mut s = three_cubes_and_two_cylinders();
    let (cut, spent) = cost(&mut s, &json!({"budget_s": 1e-12}));
    assert_eq!((&cut["pairs_not_checked"], &cut["budget_exceeded"]), (&json!(2), &json!(true)), "{cut}");
    assert_eq!(spent, (3, 2));
    assert_eq!(answer(&cut), answer(&old(&mut s, &json!({"budget_s": 1e-12}))));
    assert_eq!(kept(&s), 1, "only the cleared pair");
    // The two pairs the budget left are tested and intersected, the cleared one is not.
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((2, 2), (0, 0)));
}

/// Nothing a cancelled call worked out is kept, by the kernel's stop or by a watch.
#[test]
fn a_cancelled_call_keeps_nothing() {
    struct Cancelled;
    impl solidcraft_kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = three_cubes_and_two_cylinders();
    // The old handler first, so what the bodies keep of their own is worked out unstopped.
    old(&mut s, &json!({}));
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let _ = stop.within(|| super::interference(&mut s, &json!({})));
    assert_eq!(kept(&s), 0);
    let _ = solidcraft_kernel::watch::watching(Arc::new(Cancelled), || super::interference(&mut s, &json!({})));
    assert_eq!(kept(&s), 0);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
}

/// A pair a boolean could not tell is never kept: two large envelopes sharing a sliver too small
/// to count at their size are listed as not checked, and checked again on every call.
#[test]
fn an_unchecked_pair_is_checked_again() {
    let mut s = Session::default();
    for (name, corner) in [("A", [0.0, 0.0, 0.0]), ("B", [1999.5, 1999.5, 1999.5])] {
        run(&mut s, "component.create", json!({"name": name}));
        cube(&mut s, &format!("{name} Frame"), 2000.0, corner);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "solid.bounding_solid", json!({"component": name, "body_name": format!("{name} Envelope")}));
    }
    let p = json!({"envelopes": true});
    let (cold, warm) = same_twice(&mut s, &p);
    assert_eq!((cold, warm), ((1, 1), (1, 1)));
    let v = now(&mut s, &p);
    assert_eq!((&v["count"], &v["pairs_intersected"]), (&json!(0), &json!(1)), "{v}");
    assert_eq!(v["unchecked"].as_array().map(Vec::len), Some(1), "{v}");
    // Without `envelopes`, the frames (corner to corner) are a pair of their own.
    same_twice(&mut s, &json!({}));
}

/// An envelope's pairs are answered as an envelope's whether `envelopes` is given or the
/// envelope is named; the key tells them from the same bodies' pairs without it.
#[test]
fn envelopes_named_or_standing_in_answer_as_the_old_handler_does() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "component.create", json!({"name": "Insert part"}));
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Envelope"}));
    cube(&mut s, "Lid", 1.0, [10.5, 0.0, 0.0]);
    for p in [
        json!({}),
        json!({"envelopes": true}),
        json!({"envelopes": true, "exclude_pairs": [["Housing", "Lid"]]}),
        json!({"bodies": ["Envelope", "Housing", "Lid"]}),
        json!({"skip_within": "component"}),
        json!({"envelopes": true}),
    ] {
        same_twice(&mut s, &p);
    }
}

/// A pair with an open body (a surface strip through a block) is listed as not checked on a
/// repeated call too, and a closed pair beside it is not intersected again.
#[test]
fn an_open_bodys_pair_stays_listed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [3, -5, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let line = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [18, -5, 5], "operation": "new", "body_name": "Cube"}));
    let (_, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(warm.1, 0, "the block and the cube are not intersected again");
    let v = now(&mut s, &json!({}));
    assert!(v["unchecked"].as_array().into_iter().flatten().any(|u| u["reason"].as_str().is_some_and(|r| r.starts_with("open body"))), "{v}");
}

/// Mesh bodies are listed as before beside the solid pairs taken from the cache.
#[test]
fn mesh_bodies_stay_listed_beside_kept_pairs() {
    let mut s = Session::default();
    let meshes = super::tests::insert_two_mesh_cubes(&mut s, "pair-cache");
    assert_eq!(meshes.len(), 2, "{meshes:?}");
    cube(&mut s, "A", 10.0, [100.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [105.0, 0.0, 0.0]);
    let (_, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(warm, (0, 0));
    same_twice(&mut s, &json!({"bodies": ["A", meshes[0].as_str()]}));
}

/// Two bodies of the same geometry at the same place, each paired with a third: both pairs are
/// answered, under their own names.
#[test]
fn twin_bodies_are_answered_under_their_own_names() {
    let mut s = Session::default();
    cube(&mut s, "Twin 1", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Twin 2", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Third", 10.0, [6.0, 2.0, 1.0]);
    same_twice(&mut s, &json!({}));
    same_twice(&mut s, &json!({"bodies": ["Third"], "against": ["Twin 2", "Twin 1"]}));
}

/// `timeline.compute_all` forgets every pair, as it forgets `inspect.clearance`'s.
#[test]
fn timeline_compute_all_forgets_the_pairs() {
    let mut s = three_cubes_and_two_cylinders();
    same_twice(&mut s, &json!({}));
    assert_eq!(kept(&s), 3);
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(kept(&s), 0);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
}

/// A full cache starts over: it never holds more than [`MAX_CACHED`] pairs, and its answers stay
/// right.
#[test]
fn a_full_cache_starts_over() {
    let mut s = three_cubes_and_two_cylinders();
    if let Ok(mut cache) = s.interference_cache.lock() {
        for k in 0..MAX_CACHED as u64 {
            cache.answers.insert((k, k, [true; 3]), Answer::Apart);
        }
    }
    assert_eq!(kept(&s), MAX_CACHED);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
    assert_eq!(kept(&s), 3);
}

/// The counts behind the cache on a random scene of 40 bodies, the old handler against the first
/// and a repeated call. Run with `-- --ignored --nocapture`; the counts are what prove the gain.
#[test]
#[ignore]
fn pair_cache_bench() {
    let mut s = scene(0x9E37_79B9_7F4A_7C15, 40, 90);
    let p = json!({});
    s.world_state().unwrap();
    let t = std::time::Instant::now();
    let reference = old(&mut s, &p);
    let old_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let (first, cold) = cost(&mut s, &p);
    let first_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let (again, warm) = cost(&mut s, &p);
    let again_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(answer(&first), answer(&reference));
    assert_eq!(answer(&again), answer(&reference));
    let speedup = |before: f64, after: f64| if after > 0.0 { format!("{:.1}x", before / after) } else { "all reused".to_string() };
    println!("pairs: {} candidates, {} intersected; first call {first_ms:.1} ms", reference["pairs_candidate"], reference["pairs_intersected"]);
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    println!("| contact tests, repeated call | {} | {} | {} |", cold.0, warm.0, speedup(cold.0 as f64, warm.0 as f64));
    println!("| exact checks (booleans), repeated call | {} | {} | {} |", cold.1, warm.1, speedup(cold.1 as f64, warm.1 as f64));
    println!("| time in ms, repeated call (indicative) | {old_ms:.1} | {again_ms:.1} | {} |", speedup(old_ms, again_ms));
}
