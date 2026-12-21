//! A joint sweep measures the copies it posed for the boxes instead of posing every position a
//! second time (#28216). The command is checked against the code it replaced, kept below as
//! [`old_sweep_clearance`], to the bit: same replies, same errors.

use super::*;

const SWEEP: &str = "inspect.sweep_clearance";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

fn joint(s: &Session, name: &str) -> u64 {
    s.doc.assembly.joints.iter().find(|j| j.name == name).unwrap().id
}

/// A component with one 10 mm cube, `body` named, its corner at `x`.
fn block(s: &mut Session, component: &str, body: &str, x: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
}

/// Cubes `BA` (x 0 to 10) and `BB` (x 20 to 30) in components A and B, `BC` (x -40 to -30) in C,
/// A grounded.
fn three_blocks() -> Session {
    let mut s = Session::default();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 20.0);
    block(&mut s, "C", "BC", -40.0);
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    s
}

/// The blocks, `BB` on a slider `Rail` to `BA`: at 0 their faces touch, at 10 `BB` is where
/// `three_blocks` has it, below 0 it goes into `BA`.
fn slider() -> Session {
    let mut s = three_blocks();
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    s
}

/// The blocks, `BB` turning on a revolute `Hinge` about the vertical line midway between it and
/// `BA`: half a turn takes it through `BA`.
fn hinge() -> Session {
    let mut s = three_blocks();
    let (a, b) = (occurrence(&s, "A"), occurrence(&s, "B"));
    let at = |o: u64| json!({"occurrence": o, "point": [15, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": "Hinge"}));
    s
}

type Outcome = std::result::Result<Value, String>;

/// What a call came to, its time and measurement count left out: the reply, or the error's message.
fn outcome(r: Result<Value>) -> (Outcome, u64) {
    match r {
        Ok(mut v) => {
            let m = v.get("measurements").and_then(Value::as_u64).unwrap_or(0);
            if let Some(o) = v.as_object_mut() {
                o.remove("elapsed_ms");
                o.remove("measurements");
            }
            (Ok(v), m)
        }
        Err(e) => (Err(e.to_string()), 0),
    }
}

/// An outcome as written: every number to the bit (`-0.0` apart from `0.0`).
fn written(o: &Outcome) -> String {
    match o {
        Ok(v) => format!("ok {v}"),
        Err(e) => format!("error {e}"),
    }
}

/// `f` on `s` and `p`, with the positions it posed and the pair measurements it made.
fn counted(s: &mut Session, p: &Value, f: fn(&mut Session, &Value) -> Result<Value>) -> (Outcome, usize, u64) {
    pose_counts::take();
    let (o, m) = outcome(f(s, p));
    (o, pose_counts::take(), m)
}

/// The reference and the command on `p`: the same outcome, to the bit (excluding `elapsed_ms`
/// and `measurements`), with no more measurements than the reference. Returns the outcome with
/// the positions each posed and the measurements each made (reference first).
fn parity_measurements(s: &mut Session, p: &Value, new_first: bool) -> (Outcome, usize, usize, u64, u64) {
    let ((old, before, before_m), (new, after, after_m)) = if new_first {
        let new = counted(s, p, super::sweep_clearance);
        (counted(s, p, old_sweep_clearance), new)
    } else {
        let old = counted(s, p, old_sweep_clearance);
        (old, counted(s, p, super::sweep_clearance))
    };
    assert_eq!(written(&new), written(&old), "{p}");
    assert!(after_m <= before_m, "measurements grew ({after_m} > {before_m}) for {p}: {new:?}");
    (new, before, after, before_m, after_m)
}

/// The reference and the command on `p`: the same outcome, to the bit. Returns it with the
/// positions each posed (reference first). `new_first` runs the command first: the copies of
/// both share the session's placed bodies.
fn parity(s: &mut Session, p: &Value, new_first: bool) -> (Outcome, usize, usize) {
    let (new, before, after, _, _) = parity_measurements(s, p, new_first);
    (new, before, after)
}

fn steps(o: &Outcome) -> usize {
    o.as_ref().ok().and_then(|v| v["steps"].as_u64()).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

fn pairs_tested(o: &Outcome) -> u64 {
    o.as_ref().ok().and_then(|v| v["pairs_tested"].as_u64()).unwrap_or(0)
}

/// How many positions a sweep of an occurrence of `bodies` bodies keeps from its box pass.
fn kept_positions(bodies: usize) -> usize {
    MAX_KEPT_PLACEMENTS / bodies
}

/// Every pair measured, by name, as a sorted list: overlap, gap (its bits) or unchecked.
fn seen_list(m: &HashMap<(String, String), Seen>) -> Vec<String> {
    let mut out: Vec<String> = m
        .iter()
        .map(|((a, b), seen)| match seen {
            Seen::Overlap => format!("{a} {b} overlap"),
            Seen::Gap(d) => format!("{a} {b} gap {:x}", d.to_bits()),
            Seen::Unchecked => format!("{a} {b} unchecked"),
        })
        .collect();
    out.sort();
    out
}

fn box_bits(b: &Aabb3) -> [u64; 6] {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
}

/// What a posed copy places, to the bit: the occurrences, the joints' values, the moves not
/// captured yet and every body's world box.
fn copy_state(t: &Session) -> Vec<String> {
    let mut out = Vec::new();
    for o in &t.doc.occurrences {
        out.push(format!("occurrence {} {:?}", o.id, o.transform.map(|row| row.map(f64::to_bits))));
    }
    for j in &t.doc.assembly.joints {
        out.push(format!("joint {} {:?}", j.id, j.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()));
    }
    for (o, m) in &t.pending_moves {
        out.push(format!("move {o} {:?}", m.map(|row| row.map(f64::to_bits))));
    }
    for b in &t.world_state().unwrap().bodies {
        out.push(format!("body {} {:?}", b.name, box_bits(&world_box(b))));
    }
    out
}

/// The premise of the change: a position posed again, after others, is the same copy, and
/// measures the same once its world was placed (as the box pass leaves the copies it keeps).
#[test]
fn posing_a_position_again_gives_the_same_copy() {
    let cases = [(slider(), "Rail", [10.0, -2.5, 3.0, -10.0, 0.0]), (hinge(), "Hinge", [0.0, 45.0, 180.0, 97.5, -30.0])];
    for (s, name, positions) in cases {
        let motion = Motion::Joint { id: joint(&s, name) };
        let cache: Arc<Mutex<PairCache>> = Arc::default();
        let pairs = [("BB".to_string(), "BA".to_string()), ("BB".to_string(), "BC".to_string())];
        let firsts: Vec<(Vec<String>, Vec<String>)> = positions
            .iter()
            .map(|&x| {
                let mut t = pose(&s, &motion, x, &cache).unwrap();
                let measured = seen_list(&measure(&mut t, &pairs).unwrap());
                (copy_state(&t), measured)
            })
            .collect();
        for (&x, (state, measured)) in positions.iter().zip(&firsts).rev() {
            let mut t = pose(&s, &motion, x, &cache).unwrap();
            assert_eq!(&copy_state(&t), state, "{name} at {x}");
            assert_eq!(&seen_list(&measure(&mut t, &pairs).unwrap()), measured, "{name} at {x}");
        }
    }
}

/// Without refinement a joint sweep poses each position once, where it posed it twice.
#[test]
fn a_joint_sweep_poses_each_position_once() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 1});
    let (o, before, after) = parity(&mut s, &p, false);
    assert_eq!(steps(&o), 21, "{o:?}");
    assert!(pairs_tested(&o) > 0, "{o:?}");
    assert_eq!(after, 21, "one pose per position: {o:?}");
    assert_eq!(before, 42, "the reference posed every position twice: {o:?}");
    // The command, run as one, is this one.
    pose_counts::take();
    let r = run(&mut s, SWEEP, p);
    assert_eq!(pose_counts::take(), 21, "{r}");
}

/// Refining the first contact poses only the midpoints again, as before.
#[test]
fn a_refined_joint_sweep_saves_one_pose_per_position() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.25});
    let (o, before, after) = parity(&mut s, &p, true);
    assert_eq!(steps(&o), 5, "{o:?}");
    assert!(after > 5, "the midpoints are posed: {o:?}");
    assert_eq!(before - after, 5, "{o:?}");
}

/// Past the positions kept, the sweep poses them again: the copies held stay bounded.
#[test]
fn positions_past_the_kept_ones_are_posed_again() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.3});
    let (o, before, after) = parity(&mut s, &p, false);
    let n = steps(&o);
    let kept = kept_positions(1);
    assert!(n > kept, "{n} positions");
    assert_eq!(after, n + (n - kept), "{o:?}");
    assert_eq!(before, 2 * n, "{o:?}");
}

/// The bound counts the occurrence's bodies: one of two bodies keeps half as many positions.
#[test]
fn an_occurrence_of_more_bodies_keeps_fewer_positions() {
    let mut s = Session::default();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 20.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 30, 0], "body_name": "BB2"}));
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!(s.world_state().unwrap().bodies.iter().any(|b| b.name == "BB2"));
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.5});
    let (o, before, after) = parity(&mut s, &p, true);
    let n = steps(&o);
    let kept = kept_positions(2);
    assert!(n > kept, "{n} positions");
    assert_eq!(after, n + (n - kept), "{o:?}");
    assert_eq!(before, 2 * n, "{o:?}");
}

/// A slide poses nothing for its boxes: it poses as it did.
#[test]
fn a_slide_poses_as_before() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "contact_tolerance": 0.5});
    let (o, before, after) = parity(&mut s, &p, false);
    assert!(pairs_tested(&o) > 0, "{o:?}");
    assert_eq!(after, before, "{o:?}");
}

/// A `direction` sweep of an occurrence held by a joint is refused before boxes or position 0 are
/// measured (#32749): 1 trial pose instead of posing and measuring position 0 first.
#[test]
fn a_slide_on_a_joint_held_occurrence_refuses_before_measuring_position_zero() {
    let mut rigid = three_blocks();
    let (a, b_rigid) = (occurrence(&rigid, "A"), occurrence(&rigid, "B"));
    run(
        &mut rigid,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": a, "point": [10, 5, 5]}, "b": {"occurrence": b_rigid, "point": [20, 5, 5]}, "name": "Bolt"}),
    );
    let mut slid = slider();
    let b_slid = occurrence(&slid, "B");
    let mut turned = hinge();
    let b_turned = occurrence(&turned, "B");
    for (label, s, b, dir) in [
        ("rigid", &mut rigid, b_rigid, json!([-1, 0, 0])),
        ("slider", &mut slid, b_slid, json!([-1, 0, 0])),
        ("hinge", &mut turned, b_turned, json!([0, 0, 1])),
    ] {
        let p = json!({"occurrence": b, "direction": dir, "from": 0, "to": 50, "step": 10});
        let (o, before, after) = parity(s, &p, false);
        let err = o.as_ref().expect_err(label);
        assert!(err.contains("joints hold the occurrence in place"), "{label}: {err}");
        assert_eq!(after, 1, "{label}: refused on the single trial pose, before position 0");
        assert_eq!(before, 2, "{label}: reference posed position 0 and measured it before failing at step 1");
    }
    // Even with `against: []` (0 pairs to measure), refusal happens before boxes/culling.
    for from in [0, 10] {
        let p = json!({"occurrence": b_slid, "direction": [-1, 0, 0], "from": from, "to": 30, "step": 10, "against": []});
        let (o, count, _) = counted(&mut slid, &p, super::sweep_clearance);
        let err = o.expect_err("held occurrence must be refused even with empty against");
        assert!(err.contains("joints hold the occurrence in place"), "{err}");
        assert_eq!(count, 1, "from={from}: one trial pose");
    }
    // A sweep whose only position is 0 moves nothing and still succeeds.
    let p_zero = json!({"occurrence": b_slid, "direction": [-1, 0, 0], "from": 0, "to": 0, "step": 1});
    let (o, before, after) = parity(&mut slid, &p_zero, false);
    assert_eq!(steps(&o), 1, "{o:?}");
    assert_eq!(after, before, "{o:?}");
}

/// On a free occurrence, the trial pose is kept and reused for its position: bit-identical output
/// and no extra pose across different `from`/`to` ranges.
#[test]
fn a_free_slide_reuses_the_checked_pose_for_bit_identical_results() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 5, "to": 30, "step": 5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": -10, "to": 20, "step": 10}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 0, "step": 1}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "contact_tolerance": 0.5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "ignore_after_contact": ["BA"]}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before, after) = parity(&mut s, p, !i.is_multiple_of(2));
        assert!(o.is_ok(), "{p}: {o:?}");
        assert_eq!(after, before, "{p}: no extra pose");
    }
    // When `ignore_after_contact` freezes every pair at position 0, the kept trial copy is dropped
    // cleanly and the reply still matches the reference to the bit.
    let p_early = json!({"occurrence": b, "direction": [0, 1, 0], "from": 0, "to": 20, "step": 5, "clearance": 12, "ignore_after_contact": ["BA"]});
    let (o, _before, _after) = parity(&mut s, &p_early, false);
    assert!(o.is_ok(), "{o:?}");
}

/// A hinge turned through `BA` and back out.
#[test]
fn a_hinge_sweep_matches_the_reference() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 180, "step": 30}),
        json!({"occurrence": b, "joint": "Hinge", "from": 180, "to": -90, "step": 22.5, "contact_tolerance": 1}),
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 360, "step": 45, "clearance": 2, "ignore_after_contact": ["BA"]}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before, after) = parity(&mut s, p, !i.is_multiple_of(2));
        if pairs_tested(&o) > 0 {
            assert!(after < before, "{p}: {o:?}");
        }
    }
}

/// Edge cases: one position, nothing to test against, a pair dropped after its first contact
/// (the measurements stop early), a clearance exactly at the gap, a joint held at its limit (an
/// error in the box pass), and positions that do not fit in the world.
#[test]
fn edge_cases_match_the_reference() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let call = |extra: Value| {
        let mut p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5});
        if let (Some(fields), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            fields.extend(extra.clone());
        }
        p
    };
    // One position, `BB` in `BA`: the kept copy is measured.
    let (o, before, after) = parity(&mut s, &call(json!({"from": -5, "to": -5})), false);
    assert_eq!((steps(&o), before, after), (1, 2, 1), "{o:?}");
    // Nothing to test against: no measurement, so no pose saved.
    let (o, before, after) = parity(&mut s, &call(json!({"against": []})), true);
    if o.is_ok() {
        assert_eq!(pairs_tested(&o), 0, "{o:?}");
        assert_eq!((before, after), (5, 5), "{o:?}");
    }
    // Every pair dropped after its first contact: the measurements stop there.
    let (o, before, after) = parity(&mut s, &call(json!({"ignore_after_contact": ["BB"], "against": ["BA"]})), false);
    assert_eq!(after, 5, "{o:?}");
    assert!(before > after && before < 10, "the reference stopped early too: {o:?}");
    // A clearance of exactly the gap at 10 (10 mm): not in contact there.
    let _ = parity(&mut s, &call(json!({"clearance": 10, "contact_tolerance": 0.5})), true);
    let _ = parity(&mut s, &call(json!({"clearance": 0, "from": 0, "to": 0})), false);
    // Bad and huge values: refused the same way, or measured the same way.
    for (i, extra) in [
        json!({"step": 0}),
        json!({"step": 1e-300}),
        json!({"from": 1e300}),
        json!({"from": 0, "to": 1e300, "step": 1e300}),
        json!({"from": -1e300, "to": 0, "step": 1e300}),
        json!({"from": -0.0, "to": 0.0, "step": 1}),
        json!({"joint": "Nope"}),
        json!({"against": ["Nope"]}),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = parity(&mut s, &call(extra), i.is_multiple_of(2));
    }
    // Held at a limit: the box pass fails at the same position, having posed as many.
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -5, "max": 10}));
    let (o, before, after) = parity(&mut s, &call(json!({})), false);
    assert!(o.is_err(), "{o:?}");
    assert_eq!(before, after, "{o:?}");
}

/// A small xorshift: the same calls on every run.
struct Rng(u64);

impl Rng {
    fn bits(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A value from `lo` up to `hi`, on a 1/8 mm grid, so positions land on faces and between.
    fn grid(&mut self, lo: f64, hi: f64) -> f64 {
        let cells = ((hi - lo) * 8.0) as u64;
        lo + (self.bits() % cells.max(1)) as f64 / 8.0
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.bits().is_multiple_of(n)
    }
}

/// Random slider sweeps (fixed seed): from, to, step, clearance, tolerance, `against` and
/// `ignore_after_contact`.
#[test]
fn random_joint_sweeps_match_the_reference() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let mut rng = Rng(0x5EED_2821_6000_0001);
    for i in 0..12_usize {
        let mut p = json!({"occurrence": b, "joint": "Rail", "from": rng.grid(-12.0, 12.0), "to": rng.grid(-12.0, 12.0), "step": rng.grid(1.5, 8.0)});
        if rng.one_in(3) {
            p["clearance"] = json!(rng.grid(0.0, 12.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(0.25, 2.0));
        }
        if rng.one_in(4) {
            p["against"] = json!(if rng.one_in(2) { ["BA"] } else { ["C"] });
        }
        if rng.one_in(4) {
            p["ignore_after_contact"] = json!(["BA"]);
        }
        let (o, before, after) = parity(&mut s, &p, !i.is_multiple_of(2));
        if pairs_tested(&o) > 0 {
            assert!(after < before, "{p}: {o:?}");
        } else {
            assert_eq!(after, before, "{p}: {o:?}");
        }
    }
}

/// A component with a 10 mm cube at `[x, y, 0]`.
fn block_at(s: &mut Session, component: &str, body: &str, x: f64, y: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, y, 0], "body_name": body}));
}

/// An arm (`BB` at radius 40..50) turning about `[0, 5, 0]`, with grounded `BA` at the hub and
/// stationary `BF` in the corner of the united arc box (`[42..52, 46..56]`), which passes the
/// united-box test but stays ~8.7 mm clear at its single closest step (`45°`).
fn arm_with_far_corner_target() -> Session {
    let mut s = Session::default();
    block_at(&mut s, "A", "BA", -5.0, 0.0);
    block_at(&mut s, "B", "BB", 40.0, 0.0);
    block_at(&mut s, "F", "BF", 42.0, 46.0);
    let a = occurrence(&s, "A");
    let b = occurrence(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    let at = |o: u64| json!({"occurrence": o, "point": [0, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": "Hinge"}));
    s
}

/// A far body inside the united arc box of a 24-position hinge sweep is pruned once its
/// closest approach is seen (at most half the positions when starting at 0 deg, and exactly
/// once when starting at its closest angle, instead of all 24), with zero extra poses and a
/// bit-for-bit identical reply.
#[test]
fn a_hinge_far_body_in_united_arc_box_is_measured_once() {
    let mut s = arm_with_far_corner_target();
    let b = occurrence(&s, "B");
    let mut closest_at = None;
    for (i, p) in [
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 345, "step": 15, "against": ["BF"]}),
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 345, "step": 15, "against": ["BF"], "clearance": 5}),
    ]
    .iter()
    .enumerate()
    {
        let (o, _before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, p, i == 1);
        assert_eq!(steps(&o), 24, "{o:?}");
        assert_eq!(pairs_tested(&o), 1, "BF lies inside the united arc box: {o:?}");
        assert_eq!(before_m, 24, "reference measured every position: {o:?}");
        assert!(after_m <= 12, "far body must be pruned over at least half the sweep ({after_m} <= 12): {o:?}");
        assert_eq!(after_poses, 24, "no extra poses: {o:?}");
        if closest_at.is_none() {
            closest_at = o.as_ref().ok().and_then(|v| v["pairs"][0]["at"].as_f64());
        }
    }
    let start = closest_at.expect("closest angle of BF");
    let from_closest = json!({"occurrence": b, "joint": "Hinge", "from": start, "to": start + 345.0, "step": 15, "against": ["BF"]});
    let (o, _before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &from_closest, false);
    assert_eq!(steps(&o), 24, "{o:?}");
    assert_eq!(pairs_tested(&o), 1, "BF lies inside the united arc box: {o:?}");
    assert_eq!(before_m, 24, "reference measured every position: {o:?}");
    assert_eq!(after_m, 1, "starting at closest approach ({start} deg) measures the far body only once: {o:?}");
    assert_eq!(after_poses, 24, "no extra poses: {o:?}");
}

/// Slider (`Motion::Slide`) sweeps prune far positions, preserve earliest-step `at` ties, and
/// match the reference to the bit.
#[test]
fn a_slide_sweep_prunes_far_positions_and_matches_the_reference() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "clearance": 5, "contact_tolerance": 0.5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "ignore_after_contact": ["BA"]}),
        // Symmetric tie: passing beside BA at y = -30..30 hits the same minimum gap at -10..10,
        // while the outer trailing steps (20..30) are pruned.
        json!({"occurrence": b, "direction": [0, 1, 0], "from": -30, "to": 30, "step": 5, "clearance": 12}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, p, !i.is_multiple_of(2));
        assert!(pairs_tested(&o) > 0, "{p}: {o:?}");
        assert!(after_m < before_m, "expected fewer measurements ({before_m} -> {after_m}) for {p}: {o:?}");
        assert_eq!(after_poses, before_poses, "slide poses every step ({before_poses} vs {after_poses}) for {p}: {o:?}");
    }
    // Single-pair slide moving past BA must skip measuring the trailing clear steps.
    let single = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 60, "step": 5, "against": ["BA"]});
    let (_, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &single, false);
    assert_eq!(after_poses, before_poses, "slide poses every step: {before_poses} vs {after_poses}");
    assert!(after_m < before_m, "pruned trailing slide steps must not be measured: {before_m} -> {after_m}");
}

/// A `Motion::Slide` sweep on an occurrence held by a joint is still refused with the same error
/// even when every live pair at the non-zero position is pruned by its per-position box gap.
#[test]
fn a_held_occurrence_slide_is_still_refused_when_all_positions_are_pruned() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    // At x = 0 (`pose` does not translate), BB is 10 mm from BA (within clearance 12, tested).
    // At x = 100, BB's shifted box is 110 mm away (> max(12, 10)), so every pair is pruned;
    // the slide must still pose x = 100 and refuse because the revolute joint holds B: on its
    // single trial pose, before position 0 is measured (#32749).
    let p = json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 100, "clearance": 12, "against": ["BA"]});
    let (o, before_poses, after_poses) = parity(&mut s, &p, false);
    let err = o.expect_err("held occurrence slide must be refused");
    assert!(err.contains("joints hold the occurrence"), "unexpected error: {err}");
    assert_eq!(after_poses, 1, "refused on the single trial pose");
    assert_eq!(before_poses, 2, "the reference posed position 0 before failing at x = 100");
}

/// Seeded random sweeps across both `Motion::Slide` and `Motion::Joint` (revolute) with multiple
/// moving and target bodies, overlaps, contacts, clear gaps, ties, `clearance`,
/// `contact_tolerance`, and `ignore_after_contact`: every reply matches the reference to the bit.
#[test]
fn seeded_random_sweeps_match_the_reference_to_the_bit() {
    let mut slide_s = Session::default();
    block_at(&mut slide_s, "A", "BA", 0.0, 0.0);
    block_at(&mut slide_s, "B", "BB", 20.0, 0.0);
    run(&mut slide_s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 22, 0], "body_name": "BB2"}));
    block_at(&mut slide_s, "C", "BC", -25.0, 5.0);
    block_at(&mut slide_s, "D", "BD", 5.0, 28.0);
    let slide_b = occurrence(&slide_s, "B");

    let mut hinge_s = arm_with_far_corner_target();
    run(&mut hinge_s, "component.activate", json!({"component": "B"}));
    run(&mut hinge_s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [25, 0, 0], "body_name": "BB2"}));
    block_at(&mut hinge_s, "H", "BH", -48.0, 2.0);
    block_at(&mut hinge_s, "C", "BC", 0.0, -35.0);
    let hinge_b = occurrence(&hinge_s, "B");

    let mut rng = Rng(0x5EED_3274_7000_0001);
    let mut total_before = 0u64;
    let mut total_after = 0u64;

    for i in 0..8_usize {
        let dir = if rng.one_in(2) { [-1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let mut p = json!({
            "occurrence": slide_b,
            "direction": dir,
            "from": rng.grid(-30.0, 30.0),
            "to": rng.grid(-30.0, 30.0),
            "step": rng.grid(4.0, 14.0),
        });
        if rng.one_in(2) {
            p["clearance"] = json!(rng.grid(0.0, 12.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(0.5, 2.0));
        }
        if rng.one_in(3) {
            p["ignore_after_contact"] = json!(if rng.one_in(2) { ["BA"] } else { ["BC"] });
        }
        let (_, _, _, bm, am) = parity_measurements(&mut slide_s, &p, !i.is_multiple_of(2));
        total_before += bm;
        total_after += am;
    }

    for i in 0..8_usize {
        let mut p = json!({
            "occurrence": hinge_b,
            "joint": "Hinge",
            "from": rng.grid(-90.0, 270.0),
            "to": rng.grid(-90.0, 360.0),
            "step": rng.grid(20.0, 60.0),
            "against": ["BF", "BH", "BC"],
        });
        if rng.one_in(2) {
            p["clearance"] = json!(rng.grid(0.0, 10.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(1.0, 4.0));
        }
        if rng.one_in(3) {
            p["ignore_after_contact"] = json!(["BH"]);
        }
        let (_, _, _, bm, am) = parity_measurements(&mut hinge_s, &p, !i.is_multiple_of(2));
        total_before += bm;
        total_after += am;
    }

    assert!(total_after < total_before, "expected random sweeps to prune measurements ({total_before} -> {total_after})");
}

/// Sliding a grounded occurrence (`BA`) can carry another occurrence (`BB`) along via joints (`Rail`):
/// `BB`'s moved world box must be read from each posed state so the pair is never wrongly pruned.
#[test]
fn a_slide_that_carries_a_joined_part_matches_the_reference() {
    let mut s = slider();
    let a = occurrence(&s, "A");

    let two_step = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 100, "clearance": 12, "against": ["BB"]});
    let (o, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &two_step, false);
    assert_eq!(after_poses, before_poses);
    assert_eq!(after_m, before_m);
    let reply = o.expect("parity sweep ok");
    let intervals = reply["pairs"][0]["overlap_intervals"].as_array().unwrap();
    assert_eq!(intervals.len(), 1, "{reply}");
    assert_eq!(intervals[0][0], 0.0, "{reply}");
    assert_eq!(intervals[0][1], 100.0, "{reply}");

    let multi_step = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 25, "clearance": 12, "against": ["BB"]});
    let (o, bp, ap, bm, am) = parity_measurements(&mut s, &multi_step, true);
    assert_eq!((ap, am), (bp, bm));
    let reply = o.unwrap();
    assert_eq!(reply["pairs"][0]["overlap_intervals"], json!([[0.0, 100.0]]), "{reply}");

    let refined = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 25, "clearance": 12, "contact_tolerance": 0.5, "against": ["BB"]});
    let (o, bp, ap, bm, am) = parity_measurements(&mut s, &refined, false);
    assert_eq!((ap, am), (bp, bm));
    assert!(o.is_ok());
}

/// A joint sweep whose `positions * bodies` exceeds the kept-box cap stops storing rows beyond
/// the cap and measures remaining positions without pruning, preserving bit-for-bit parity.
#[test]
fn joint_sweep_past_kept_box_limit_keeps_exact_parity_without_pruning() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    // Two bodies take part (`BB` moves, against `BA`): with a limit of 4 boxes, 2 rows fit (steps 0 and 1).
    let _guard = pose_counts::BoxLimitGuard::set(4);
    let p = json!({"occurrence": b, "joint": "Rail", "from": -10, "to": 50, "step": 10, "against": ["BA"], "clearance": 12});
    let (o, _, _, before_m, after_m) = parity_measurements(&mut s, &p, false);
    assert!(o.is_ok());
    assert_eq!(pose_counts::take_kept_rows(), 2, "must cap kept rows at 4 / 2 = 2");
    // Step 0 (-10, min=0), step 1 (0, min=0), step 2 (10, min=0, row absent), step 3 (20, absent)... -> all 7 steps measured.
    assert_eq!(after_m, 7, "positions past kept box cap must be measured without pruning");
    assert_eq!(before_m, 7);
}

/// Positions posed, before and after: `cargo test -p solidcraft-engine --lib
/// cmd::sweep_clearance::pose_tests -- --ignored --nocapture`.
#[test]
#[ignore = "bench: prints the poses before and after"]
fn bench_sweep_clearance_poses() {
    let mut rows = Vec::new();
    let mut slid = slider();
    let b = occurrence(&slid, "B");
    let mut turned = hinge();
    let arm = occurrence(&turned, "B");
    let cases = [
        ("slider, 21 positions", &mut slid, json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 1})),
        ("hinge, 25 positions", &mut turned, json!({"occurrence": arm, "joint": "Hinge", "from": 0, "to": 360, "step": 15})),
    ];
    for (name, s, p) in cases {
        let (_, before, after) = parity(s, &p, false);
        rows.push((name, before, after));
    }
    let more = [
        ("slider refined, 5 positions", json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.05})),
        ("slider, 101 positions (past the kept)", json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.2})),
        ("slide, 7 positions (unchanged)", json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5})),
    ];
    for (name, p) in more {
        let (_, before, after) = parity(&mut slid, &p, false);
        rows.push((name, before, after));
    }
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, before, after) in rows {
        println!("| {name} | {before} poses | {after} poses | {:.2}x |", before as f64 / after.max(1) as f64);
    }
}

/// `inspect.sweep_clearance` as it was before #28216, unchanged but for the paths of its
/// sibling modules: the reference the command is checked against.
fn old_sweep_clearance(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    let number = |k: &str| num(p, k).ok_or_else(|| bad(CMD, format!("`{k}` must be a finite number")));
    let (from, to, step) = (number("from")?, number("to")?, number("step")?);
    if step <= 0.0 {
        return Err(bad(CMD, "`step` must be above 0"));
    }
    let optional = |k: &str, above: bool, max: f64| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => match num(p, k) {
                Some(v) if (0.0..=max).contains(&v) && (!above || v > 0.0) => Ok(Some(v)),
                _ if above => Err(bad(CMD, format!("`{k}` must be a number above 0 and at most {max}"))),
                _ => Err(bad(CMD, format!("`{k}` must be a number from 0 to {max}"))),
            },
        }
    };
    let threshold = optional("clearance", false, MAX_CLEARANCE)?.unwrap_or(0.0);
    let tolerance = optional("contact_tolerance", true, 1e6)?;

    // The positions: from, from ± step, …, and to.
    let intervals = ((to - from).abs() / step).floor();
    if intervals >= MAX_STEPS as f64 {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let sign = if to >= from { 1.0 } else { -1.0 };
    let mut positions: Vec<f64> = (0..=intervals as usize).map(|k| from + sign * step * k as f64).collect();
    if positions.last().is_some_and(|last| (to - last).abs() > 1e-9) {
        positions.push(to);
    }
    if positions.len() > MAX_STEPS {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let cache: Arc<Mutex<PairCache>> = Arc::default();
    let cancelled = || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());

    let occurrence = crate::cmd::joints::occurrence_id(s, p.get("occurrence"), CMD)?;
    if occurrence == 0 {
        return Err(bad(CMD, "`occurrence` must be an occurrence: the root does not move"));
    }
    let given = |k: &str| !p.get(k).is_none_or(Value::is_null);
    let motion = match (given("direction"), given("joint")) {
        (true, false) => {
            let direction = p.get("direction").and_then(direction3).ok_or_else(|| bad(CMD, "`direction` must be a direction [x, y, z]"))?;
            let direction = solidcraft_doc::unit_direction(direction).ok_or_else(|| bad(CMD, "`direction` must not be zero"))?;
            Motion::Slide { occurrence, direction }
        }
        (false, true) => Motion::Joint { id: crate::cmd::joints::joint_id(s, p.get("joint"), CMD)? },
        _ => return Err(bad(CMD, "give exactly one of `direction` (a translation) and `joint` (a joint to drive)")),
    };

    // The bodies, in world placement, and the occurrences they sit in.
    let world = s.world_state()?;
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let solid: Vec<&solidcraft_doc::ModelBody> = world.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    if solid.len() > MAX_BODIES {
        return Err(bad(CMD, format!("at most {MAX_BODIES} bodies")));
    }
    let under = |id: u64| -> Vec<String> {
        solid.iter().filter(|b| paths.get(&b.name).is_some_and(|path| path.contains(&id))).map(|b| b.name.clone()).collect()
    };
    let resolve = |token: &str| -> Result<HashSet<String>> {
        if solid.iter().any(|b| b.name == token) {
            return Ok(HashSet::from([token.to_string()]));
        }
        let id = crate::cmd::joints::occurrence_id(s, Some(&Value::String(token.to_string())), CMD)
            .map_err(|_| bad(CMD, format!("no body or occurrence `{token}`")))?;
        let names = if id == 0 { Vec::new() } else { under(id) };
        if names.is_empty() {
            return Err(bad(CMD, format!("`{token}` holds no solid body")));
        }
        Ok(names.into_iter().collect())
    };
    let moving = under(occurrence);
    if moving.is_empty() {
        return Err(bad(CMD, "the occurrence holds no solid body to sweep"));
    }
    let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();
    let candidates: Vec<String> = if given("against") {
        let mut out: Vec<String> = Vec::new();
        for token in string_list(CMD, p, "against")? {
            for name in resolve(&token)? {
                if !moving_set.contains(name.as_str()) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out.sort();
        out
    } else {
        let envelopes = crate::cmd::envelopes::Envelopes::of(s, &world);
        solid.iter().filter(|b| !moving_set.contains(b.name.as_str()) && envelopes.by_default(&b.name, false)).map(|b| b.name.clone()).collect()
    };

    let mut ignore = Ignore::default();
    match p.get("ignore_after_contact") {
        None | Some(Value::Null) => {}
        Some(v) => {
            let entries: Vec<&Value> = match v {
                Value::Array(list) => list.iter().collect(),
                one => vec![one],
            };
            let message = "`ignore_after_contact` must list bodies, occurrences and [a, b] pairs of them";
            if entries.len() > MAX_IGNORED {
                return Err(bad(CMD, format!("`ignore_after_contact` must list at most {MAX_IGNORED} entries")));
            }
            for entry in entries {
                match entry {
                    Value::String(name) => ignore.names.extend(resolve(name)?),
                    Value::Array(two) => match two.as_slice() {
                        [Value::String(x), Value::String(y)] => ignore.pairs.push((resolve(x)?, resolve(y)?)),
                        _ => return Err(bad(CMD, message)),
                    },
                    _ => return Err(bad(CMD, message)),
                }
            }
        }
    }

    // Each body's box over the whole travel: bodies whose boxes stay apart are never tested.
    let relevant: HashSet<&str> = moving.iter().chain(&candidates).map(String::as_str).collect();
    let mut swept: HashMap<String, Aabb3> = HashMap::new();
    match &motion {
        Motion::Slide { direction, .. } => {
            let (lowest, highest) = positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
            for b in solid.iter().filter(|b| relevant.contains(b.name.as_str())) {
                let bx = world_box(b);
                let reach = if moving_set.contains(b.name.as_str()) {
                    shifted(&bx, *direction * lowest).union(&shifted(&bx, *direction * highest))
                } else {
                    bx
                };
                swept.insert(b.name.clone(), reach);
            }
        }
        Motion::Joint { .. } => {
            for &x in &positions {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                let t = pose(s, &motion, x, &cache)?;
                let at = t.world_state()?;
                for b in at.bodies.iter().filter(|b| !b.body.is_mesh() && relevant.contains(b.name.as_str())) {
                    let bx = world_box(b);
                    let entry = swept.entry(b.name.clone()).or_insert(Aabb3::EMPTY);
                    *entry = entry.union(&bx);
                }
            }
        }
    }
    let mut tested: Vec<(String, String)> = Vec::new();
    for a in &moving {
        for b in &candidates {
            if let (Some(ba), Some(bb)) = (swept.get(a), swept.get(b))
                && box_gap(&ba.inflated(threshold + BOX_SLACK), bb) <= 0.0
            {
                tested.push((a.clone(), b.clone()));
            }
        }
    }
    let pairs_culled = (moving.len() * candidates.len()).saturating_sub(tested.len());
    if tested.len() > MAX_PAIRS {
        return Err(bad(CMD, format!("{} pairs to test, at most {MAX_PAIRS}: narrow `against`", tested.len())));
    }
    if tested.len().saturating_mul(positions.len()) > MAX_MEASUREMENTS {
        return Err(bad(
            CMD,
            format!(
                "{} pairs at {} positions is more than {MAX_MEASUREMENTS} measurements: raise `step` or narrow `against`",
                tested.len(),
                positions.len()
            ),
        ));
    }

    let mut states: Vec<PairState> = tested
        .iter()
        .map(|(a, b)| {
            let ignored = ignore.matches(a, b);
            PairState::new(a.clone(), b.clone(), ignored)
        })
        .collect();
    let mut measurements = 0usize;
    for &x in &positions {
        if cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        let live: Vec<(String, String)> = states.iter().filter(|st| !st.frozen).map(|st| (st.a.clone(), st.b.clone())).collect();
        if live.is_empty() {
            break;
        }
        let mut t = pose(s, &motion, x, &cache)?;
        let seen = measure(&mut t, &live)?;
        measurements += live.len();
        for st in states.iter_mut().filter(|st| !st.frozen) {
            let observed = seen.get(&key(&st.a, &st.b)).copied().unwrap_or(Seen::Unchecked);
            if st.observe(x, observed, threshold) && st.ignored {
                st.close_run();
                st.frozen = true;
            }
        }
    }

    // First contacts: the first position in contact, or with `contact_tolerance` the middle of
    // the interval, halved until it is that small, between it and the clear position before it.
    // Pairs whose intervals are the same are halved together, on one pose; the work stops, the
    // intervals left as they are, when the measurements run out.
    for st in &mut states {
        st.close_run();
    }
    let mut first_contacts: Vec<Option<f64>> = states.iter().map(|st| st.first.map(|(first, _)| first)).collect();
    let mut brackets: Vec<Option<(f64, f64)>> = states
        .iter()
        .map(|st| match (st.first, tolerance) {
            (Some((hi, Some(lo))), Some(_)) => Some((lo, hi)),
            _ => None,
        })
        .collect();
    let mut refinement_truncated = false;
    if let Some(tol) = tolerance {
        for _ in 0..MAX_REFINEMENTS {
            if refinement_truncated {
                break;
            }
            let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
            for (i, bracket) in brackets.iter().enumerate() {
                if let Some((lo, hi)) = *bracket
                    && (hi - lo).abs() > tol
                {
                    groups.entry(((lo + hi) / 2.0).to_bits()).or_default().push(i);
                }
            }
            if groups.is_empty() {
                break;
            }
            for (bits, members) in groups {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                if measurements >= MAX_MEASUREMENTS {
                    refinement_truncated = true;
                    break;
                }
                let mid = f64::from_bits(bits);
                let listed: Vec<(String, String)> = members.iter().filter_map(|&i| states.get(i)).map(|st| (st.a.clone(), st.b.clone())).collect();
                let mut t = pose(s, &motion, mid, &cache)?;
                let seen = measure(&mut t, &listed)?;
                measurements += listed.len();
                for (&i, (a, b)) in members.iter().zip(&listed) {
                    let observed = seen.get(&key(a, b)).copied().unwrap_or(Seen::Unchecked);
                    if let Some(bracket) = brackets.get_mut(i) {
                        match (observed.in_contact(threshold), *bracket) {
                            (Some(true), Some((lo, _))) => *bracket = Some((lo, mid)),
                            (Some(false), Some((_, hi))) => *bracket = Some((mid, hi)),
                            // Not measurable here: the interval stays as it is, and is not halved again.
                            _ => {
                                if let (Some((lo, hi)), Some(first)) = (*bracket, first_contacts.get_mut(i)) {
                                    *first = Some((lo + hi) / 2.0);
                                }
                                *bracket = None;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut pairs: Vec<SweepPair> = Vec::new();
    for ((st, first), bracket) in states.into_iter().zip(first_contacts).zip(brackets) {
        let first_contact = match bracket {
            Some((lo, hi)) => Some((lo + hi) / 2.0),
            None => first,
        };
        pairs.push(SweepPair {
            a: st.a,
            b: st.b,
            min_clearance: st.min.map(|(least, _)| least),
            at: st.min.map(|(_, at)| at),
            overlap_intervals: st.intervals,
            first_contact,
            unchecked_steps: st.unchecked,
        });
    }
    pairs.sort_by(|x, y| match (x.min_clearance, y.min_clearance) {
        (Some(m), Some(n)) => m.total_cmp(&n).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => (&x.a, &x.b).cmp(&(&y.a, &y.b)),
    });
    let reply = SweepClearance {
        intended: Vec::new(),
        pairs_tested: pairs.len(),
        pairs,
        steps: positions.len(),
        pairs_culled,
        measurements,
        refinement_truncated,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}
