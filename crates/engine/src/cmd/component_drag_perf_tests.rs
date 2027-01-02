//! `drag_group` looks placements and components up in indexes built once (#27892). The previous
//! implementation is kept here as the reference: both must give the same placements or the same
//! refusal, and the indexed one must visit far fewer elements.
use std::cell::Cell;

use cad_values::Vec3;
use solidcraft_doc::joints::{Joint, JointKind, JointOrigin, Snap};
use solidcraft_doc::{Component, Document, IDENTITY, Occurrence};

use super::{MAX_MOVED, PROBES, refused};
use crate::{Result, Session};

thread_local!(static REF_PROBES: Cell<u64> = const { Cell::new(0) });

fn count(n: usize) {
    REF_PROBES.with(|p| p.set(p.get() + n as u64));
}

/// `doc.occurrences.iter().find(|o| o.id == id)`, counting the elements it looks at.
fn find_occurrence(doc: &Document, id: u64) -> Option<&Occurrence> {
    let mut seen = 0;
    let found = doc.occurrences.iter().find(|o| {
        seen += 1;
        o.id == id
    });
    count(seen);
    found
}

/// `Document::component_within` as it was, counting the components it looks at.
fn reference_component_within(doc: &Document, a: u64, b: u64) -> bool {
    let mut c = a;
    for _ in 0..1000 {
        if c == b {
            return true;
        }
        if c == 0 {
            return false;
        }
        let mut seen = 0;
        let parent = doc.components.iter().find(|x| {
            seen += 1;
            x.id == c
        });
        count(seen);
        match parent {
            Some(x) => c = x.parent,
            None => return false,
        }
    }
    false
}

/// `Session::drag_group` before #27892: every question rescans the occurrences and components. It is
/// given the same joints: the design's and those that hold parts in their components (#44377).
fn reference_drag_group(s: &Session, path: &[u64]) -> Moves {
    let placement = s.occurrence_placement(path)?;
    let doc = &s.doc;
    let name = |id: u64| doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone());
    let dragged = placement.occurrence;
    if placement.grounded {
        return Err(refused(format!("{} is grounded", placement.name)));
    }
    if let Some(group) = s.held_by_rigid_group(dragged) {
        let group = doc.components.iter().find(|c| c.id == group).map(|c| c.name.clone()).unwrap_or_default();
        if doc.link_keeping_occurrence(dragged).is_some() {
            return Err(refused(format!(
                "{} is inside the linked subassembly {group}, which places it: drag {group}, or drive the joints of a flexible occurrence of it",
                placement.name
            )));
        }
        return Err(refused(format!("{} is held in {group} by a rigid group: drag {group}, or Unlock Contents first", placement.name)));
    }
    let within = |o: u64, top: u64| -> bool {
        if o == top {
            return true;
        }
        let (Some(o), Some(top)) = (find_occurrence(doc, o), find_occurrence(doc, top)) else {
            return false;
        };
        o.parent != 0 && (reference_component_within(doc, o.parent, top.component) || doc.inside_component(o.parent, top.component))
    };
    let ties = doc.component_ties(&doc.rigid_group_joints());
    let joints: Vec<_> = doc.assembly.joints.iter().filter(|j| !j.suppressed).chain(&ties).collect();
    let mut members = vec![dragged];
    for _ in 0..MAX_MOVED {
        let inside = |o: u64| members.iter().any(|m| within(o, *m));
        let next = joints.iter().find_map(|j| match (inside(j.a.occurrence), inside(j.b.occurrence)) {
            (true, false) => Some((j, j.b.occurrence)),
            (false, true) => Some((j, j.a.occurrence)),
            _ => None,
        });
        let Some((joint, other)) = next else {
            break;
        };
        if other == 0 {
            return Err(refused(format!("{} holds {} to the design's origin", joint.name, placement.name)));
        }
        if doc.occurrences.iter().any(|o| o.id == other && o.grounded) {
            return Err(refused(format!(
                "{} holds {} to grounded {}: it moves only as far as its joints allow (joint.reach)",
                joint.name,
                placement.name,
                name(other)
            )));
        }
        if path.contains(&other) || within(dragged, other) {
            return Err(refused(format!("{} holds {} to the assembly it is in: drag {}", joint.name, placement.name, name(other))));
        }
        members.push(other);
        if members.len() > MAX_MOVED {
            return Err(refused(format!("the chain of joints {} is in moves more than {MAX_MOVED} parts", placement.name)));
        }
    }
    let tops: Vec<u64> = members.iter().copied().filter(|m| !members.iter().any(|o| o != m && within(*m, *o))).collect();
    let mut out = vec![path.to_vec()];
    for m in tops.into_iter().filter(|m| *m != dragged) {
        let parent = doc.occurrences.iter().find(|o| o.id == m).map_or(0, |o| o.parent);
        let mut chain = doc.first_path(parent);
        chain.push(m);
        out.push(chain);
    }
    Ok(out)
}

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
}

fn joint(id: u64, a: u64, b: u64, suppressed: bool) -> Joint {
    let at = |o| JointOrigin::new(o, Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
    Joint {
        id,
        name: format!("J{id}"),
        kind: JointKind::Rigid,
        a: at(a),
        b: at(b),
        values: Vec::new(),
        limits: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0, 0.0],
        angle: 0.0,
        suppressed,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
    }
}

fn occurrence(id: u64, component: u64, parent: u64, grounded: bool) -> Occurrence {
    Occurrence {
        id,
        component,
        parent,
        name: format!("O{id}"),
        transform: IDENTITY,
        base_transform: None,
        grounded,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

fn component(id: u64, parent: u64) -> Component {
    Component { id, name: format!("C{id}"), parent, ..Default::default() }
}

fn session(components: Vec<Component>, occurrences: Vec<Occurrence>, joints: Vec<Joint>) -> Session {
    let mut s = Session::default();
    let doc = s.doc_mut();
    doc.components = components.into();
    doc.occurrences = occurrences;
    doc.assembly.joints = joints;
    s
}

/// What a drag moves, or why it can't.
type Moves = Result<Vec<Vec<u64>>>;

/// Run both implementations on the same placement: (reference, indexed, reference probes,
/// indexed probes).
fn both(s: &Session, id: u64) -> (Moves, Moves, u64, u64) {
    REF_PROBES.with(|p| p.set(0));
    let old = reference_drag_group(s, &[id]);
    let old_probes = REF_PROBES.with(Cell::get);
    PROBES.with(|p| p.set(0));
    let new = s.drag_group(&[id]);
    (old, new, old_probes, PROBES.with(Cell::get))
}

fn same(old: &Moves, new: &Moves, what: &str) {
    match (old, new) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{what}"),
        (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string(), "{what}"),
        _ => panic!("{what}: {old:?} != {new:?}"),
    }
}

/// A random design: shared components, nesting, ground, duplicated ids, unknown and root ids in
/// the joints, suppressed joints, and (when `cycles`) component parents that loop.
fn random_design(rng: &mut Rng, cycles: bool) -> Session {
    let n = 3 + rng.below(20);
    let mut components: Vec<Component> = (1..=n)
        .map(|id| {
            let parent = match rng.below(3) {
                0 => 0,
                _ if cycles => 1 + rng.below(n + 1),
                _ => rng.below(id),
            };
            component(id, parent)
        })
        .collect();
    // Later components with an id already used: the first one must keep deciding.
    for _ in 0..rng.below(3) {
        components.push(component(1 + rng.below(n), rng.below(n + 1)));
    }
    let mut occurrences: Vec<Occurrence> = (1..=n + 3)
        .map(|id| {
            let parent = if id <= 4 || rng.below(3) == 0 { 0 } else { 1 + rng.below(n) };
            occurrence(id, 1 + rng.below(n), parent, rng.below(8) == 0)
        })
        .collect();
    for _ in 0..rng.below(3) {
        let id = 5 + rng.below(n);
        occurrences.push(occurrence(id, 1 + rng.below(n), rng.below(n + 1), false));
    }
    let joints = (0..rng.below(30))
        .map(|k| {
            let a = 1 + rng.below(n + 3);
            let b = match rng.below(6) {
                0 => 0,
                1 => n + 10,
                2 => a,
                _ => (a + rng.below(4)).min(n + 3).max(1),
            };
            joint(100 + k, a, b, rng.below(10) == 0)
        })
        .collect();
    session(components, occurrences, joints)
}

#[test]
fn indexed_drag_group_matches_the_reference_on_random_designs() {
    let mut rng = Rng(0x2789_2000_dead_beef);
    let (mut ok, mut refused_count) = (0, 0);
    for case in 0..600 {
        let s = random_design(&mut rng, case % 5 == 4);
        for id in 1..=4 {
            if s.occurrence_placement(&[id]).is_err() {
                continue;
            }
            let (old, new, ..) = both(&s, id);
            same(&old, &new, &format!("case {case}, drag {id}"));
            if old.is_ok() {
                ok += 1;
            } else {
                refused_count += 1;
            }
        }
    }
    assert!(ok > 10 && refused_count > 10, "the random designs should reach both outcomes: {ok} ok, {refused_count} refused");
}

#[test]
fn the_reference_component_walk_is_the_documents() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..200 {
        let s = random_design(&mut rng, true);
        for a in 0..14 {
            for b in 0..14 {
                assert_eq!(reference_component_within(&s.doc, a, b), s.doc.component_within(a, b), "{a} within {b}");
            }
        }
    }
}

#[test]
fn edge_cases_refuse_and_move_as_before() {
    // 1 is dragged. 2 and 3 are free; 4 is grounded; 5 sits inside component 2; 6 is a second
    // placement of component 2 (so 2 and 6 share contents); id 9 is no placement. The second
    // component 5 and the second placement 3 repeat an id: the first of each decides.
    let components = vec![component(1, 0), component(2, 0), component(3, 0), component(4, 0), component(5, 2), component(5, 0)];
    let occurrences = vec![
        occurrence(1, 1, 0, false),
        occurrence(2, 2, 0, false),
        occurrence(3, 3, 0, false),
        occurrence(4, 4, 0, true),
        occurrence(5, 5, 2, false),
        occurrence(6, 2, 0, false),
        occurrence(3, 3, 5, false),
    ];
    let cases: Vec<(&str, Vec<Joint>)> = vec![
        ("no joints", vec![]),
        ("joint to a free part", vec![joint(10, 1, 2, false)]),
        ("joint to a part inside the first one's neighbour", vec![joint(10, 1, 2, false), joint(11, 5, 3, false)]),
        ("joint to the origin", vec![joint(10, 1, 0, false)]),
        ("joint to ground", vec![joint(10, 1, 4, false)]),
        ("joint to an unknown id", vec![joint(10, 1, 9, false)]),
        ("joint of a part to itself", vec![joint(10, 1, 1, false)]),
        ("suppressed joint", vec![joint(10, 1, 4, true)]),
        ("a chain and a duplicate id", vec![joint(10, 3, 1, false), joint(11, 3, 6, false)]),
        ("a joint the other way round", vec![joint(10, 2, 1, false), joint(11, 5, 6, false)]),
    ];
    for (what, joints) in cases {
        let s = session(components.clone(), occurrences.clone(), joints);
        for id in [1, 2, 3, 6] {
            let (old, new, ..) = both(&s, id);
            same(&old, &new, &format!("{what}, drag {id}"));
            if what.contains("a part inside") && id == 3 {
                assert_eq!(new.unwrap(), [[3], [2], [1]], "5 takes along 2, which it is inside, and what 2 is joined to");
            }
        }
    }
    // Component parents that loop never end the walk early or late.
    let looped = vec![component(1, 2), component(2, 1), component(3, 0)];
    let s = session(
        looped,
        vec![occurrence(1, 1, 0, false), occurrence(2, 2, 1, false), occurrence(3, 3, 2, false)],
        vec![joint(10, 1, 3, false), joint(11, 2, 3, false)],
    );
    let (old, new, ..) = both(&s, 1);
    same(&old, &new, "looping components");
}

/// `chain` placements joined one after the other (listed last to first, behind `decoys`
/// joints between other placements), among `n` placements in all.
fn assembly(n: u64, decoys: u64, chain: u64) -> Session {
    let components: Vec<Component> = (1..=n).map(|id| component(id, if id > chain + 1 && id % 3 == 0 { id - 1 } else { 0 })).collect();
    let occurrences: Vec<Occurrence> = (1..=n).map(|id| occurrence(id, id, if id > chain + 1 && id % 3 == 1 { id - 1 } else { 0 }, false)).collect();
    let mut rng = Rng(0x5eed_0027_8920_0001);
    let span = n - chain;
    let mut joints: Vec<Joint> = (0..decoys)
        .map(|k| {
            let a = chain + 1 + rng.below(span);
            let b = chain + 1 + rng.below(span);
            joint(1000 + k, a, if a == b { chain + 1 + (a - chain) % span } else { b }, false)
        })
        .collect();
    joints.extend((1..chain).rev().map(|k| joint(k, k, k + 1, false)));
    session(components, occurrences, joints)
}

/// The counts for one assembly, after checking that both implementations agree.
fn counts(n: u64, decoys: u64, chain: u64) -> (u64, u64) {
    let s = assembly(n, decoys, chain);
    let (old, new, before, after) = both(&s, 1);
    same(&old, &new, "assembly");
    assert_eq!(new.unwrap().len() as u64, chain, "the whole chain moves");
    (before, after)
}

#[test]
fn the_indexes_cut_the_elements_visited_by_a_large_factor() {
    let (before, after) = counts(600, 150, 8);
    assert!(before > 1_000_000, "the reference rescans: {before}");
    assert!(after * 100 < before, "{before} -> {after}");
}

#[test]
fn a_drag_stops_at_the_cap_on_the_chain() {
    let moves = |members: u64| assembly(members, 0, members).drag_group(&[1]);
    assert_eq!(moves(MAX_MOVED as u64).unwrap().len(), MAX_MOVED);
    let error = moves(MAX_MOVED as u64 + 1).unwrap_err().to_string();
    assert!(error.contains(&format!("moves more than {MAX_MOVED} parts")), "{error}");
}

#[test]
#[ignore = "prints the counts: cargo test -p solidcraft-engine --lib component_drag::perf_tests::bench -- --ignored --nocapture"]
fn bench_five_thousand_placements_a_thousand_joints() {
    let (before, after) = counts(5000, 988, 12);
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    println!("| drag_group, N=5000, J=1000 (elements visited) | {before} | {after} | {:.0}x |", before as f64 / after as f64);
    assert!(after * 1000 < before);
}

fn free_drag_scene() -> Session {
    let mut fixed = joint(5, 2, 3, false);
    fixed.flip = true;
    let mut s = session(vec![component(1, 0)], vec![occurrence(2, 1, 0, true), occurrence(3, 1, 0, false), occurrence(4, 1, 0, false)], vec![fixed]);
    s.doc_mut().next_id = 6;
    s.refresh();
    s
}

fn drag_and_count(s: &mut Session) -> usize {
    use crate::cmd::joints::solve_counts;
    solve_counts::take();
    let reply = s.execute("occurrence.drag", &serde_json::json!({"path":[4], "at":[0,0,0], "point":[0,1,0]})).unwrap();
    assert_eq!(reply["moved"], serde_json::json!([4]));
    solve_counts::take().0
}

#[test]
fn dragging_a_free_copy_keeps_the_solution_of_other_copies() {
    for capture in [false, true] {
        let (mut s, mut full) = (free_drag_scene(), free_drag_scene());
        if capture {
            for session in [&mut s, &mut full] {
                session.execute("assemble.begin", &serde_json::json!({})).unwrap();
            }
        }
        for step in 1..=3 {
            full.joints_settled = None;
            assert_eq!(drag_and_count(&mut full), 1);
            let solves = drag_and_count(&mut s);
            if step > 1 {
                assert_eq!(solves, 0, "step {step}, capture {capture}");
            }
            assert_eq!(s.doc.occurrences, full.doc.occurrences);
            assert_eq!(s.doc.assembly, full.doc.assembly);
            assert_eq!(s.joint_issues(), full.joint_issues());
            assert_eq!(s.model.resolved_occurrences(), full.model.resolved_occurrences());
            assert_eq!(s.model.resolved_joints(), full.model.resolved_joints());
            assert_eq!(s.model.param_errors, full.model.param_errors);
            if capture {
                assert!(s.model.is_current(&s.doc));
                assert!(s.model.fingerprinted_for(&s.doc));
            }
            assert_eq!(s.doc.features.len(), usize::from(capture));
            assert_eq!(s.occurrence_placement(&[4]).unwrap().local[3][1], f64::from(step));
            assert_eq!(s.occurrence_placement(&[2]).unwrap().local, IDENTITY);
        }
    }
}

#[test]
fn a_free_drag_requires_a_clean_ordinary_solve() {
    let mut s = free_drag_scene();
    drag_and_count(&mut s);
    s.joints_placed();
    assert_eq!(drag_and_count(&mut s), 1, "a drive can hold values");
    s.doc_mut().assembly.joints[0].offset = 3.0;
    assert_eq!(drag_and_count(&mut s), 1, "a placement input changed");
    assert_eq!(s.occurrence_placement(&[3]).unwrap().local[3][2].abs(), 3.0);
    assert_eq!(drag_and_count(&mut s), 1, "the previous solve moved a part");
    assert_eq!(drag_and_count(&mut s), 0);
    s.doc_mut().assembly.contact_all = true;
    s.refresh();
    assert_eq!(drag_and_count(&mut s), 1, "contact is outside this proof");

    let mut s = free_drag_scene();
    s.doc_mut().occurrences.push(occurrence(6, 1, 0, false));
    s.doc_mut().next_id = 7;
    s.doc_mut().configs.columns.push(solidcraft_doc::config::Column::SuppressOccurrence(6));
    s.doc_mut().configs.suppressed_occurrences.insert(6);
    s.refresh();
    assert!(s.doc.inactive_pattern_occurrences().contains(&6));
    drag_and_count(&mut s);
    assert_eq!(drag_and_count(&mut s), 1, "a configuration suppresses another copy");
}

#[test]
fn a_captured_drag_requires_stationary_joint_endpoints() {
    let mut s = free_drag_scene();
    s.execute("assemble.begin", &serde_json::json!({})).unwrap();
    drag_and_count(&mut s);
    s.remember_placement(crate::DragProof::Captured);
    let input = s.captured_drag_inputs().unwrap();
    assert!(input.assembly.joints.is_empty());
    assert_eq!(s.doc.assembly.joints.len(), 1);
    s.doc_mut().occurrences[1].base_transform = Some(IDENTITY);
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_none());
    s.doc_mut().occurrences[1].base_transform = None;
    s.doc_mut().assembly.joints[0].b.occurrence = 4;
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_none());
}

fn picked_scene(snap: &serde_json::Value) -> Session {
    use serde_json::json;
    let mut s = free_drag_scene();
    let d = s.doc_mut();
    let solid = if snap["type"] == "circle_center" {
        json!({"type":"cylinder","base":[0,0,0],"axis":[0,0,1],"radius":"5","height":"10","operation":"new_body"})
    } else {
        json!({"type":"box","corner":[-5,-5,0],"length":"10","width":"10","height":"10","operation":"new_body"})
    };
    let sketch = json!({"type":"sketch","plane":{"name":"XY","type":"origin"},"sketch":{
        "constraints":[],"curves":[],"counters":{"p":1},"points":[{"id":"origin","fixed":true,"pos":[0,0]},{"id":"p1","fixed":false,"pos":[2,3]}]}});
    for kind in [solid, sketch] {
        d.add_feature_in(serde_json::from_value(kind).unwrap(), None, 1).unwrap();
    }
    let j = &mut d.assembly.joints[0];
    j.a.snap = serde_json::from_value(snap.clone()).unwrap();
    j.b.snap = j.a.snap.clone();
    s.refresh();
    assert!(s.joint_issues().is_empty());
    assert!(!s.model.is_stale());
    s
}

fn picked_frames() -> [serde_json::Value; 5] {
    use serde_json::json;
    [
        json!({"type":"face_center","pick":[0,0,10],"face":"F6:+z","x":{"face":"F6:+x","pick":[5,0,5]}}),
        json!({"type":"edge","pick":[0,-5,10],"edge":"F6:+z|F6:-y","face":"F6:+z"}),
        json!({"type":"circle_center","pick":[5,0,10],"face":"F6:side","end":"F6:top","x":[1,0,0]}),
        json!({"type":"sketch_point","sketch":7,"point":"p1","x":[1,0,0]}),
        json!({"type":"point","point":[0,0,0]}),
    ]
}

#[test]
fn picked_joint_frames_survive_direct_and_captured_free_drags() {
    use serde_json::json;
    use solidcraft_doc::FeatureKind;
    for snap in picked_frames() {
        let (mut fast, mut full) = (picked_scene(&snap), picked_scene(&snap));
        for phase in 0..4 {
            for s in [&mut fast, &mut full] {
                if phase == 1 {
                    s.execute("assemble.begin", &json!({})).unwrap();
                } else if phase >= 2 {
                    // First an independent sketch, then a new solid on the root.
                    let kind = if phase == 2 { &s.doc.features[1] } else { &s.doc.features[0] }.kind.clone();
                    s.doc_mut().add_feature(kind, None).unwrap();
                    s.refresh();
                }
            }
            // A newly built solid can still invalidate the first drag's proof.
            // Compare every move and require three consecutive skips once settled.
            for step in 0..5 {
                full.joints_settled = None;
                assert_eq!(drag_and_count(&mut full), 1);
                let solves = drag_and_count(&mut fast);
                if step >= 2 {
                    assert_eq!(solves, 0, "{snap}, phase {phase}, step {step}");
                }
                assert_eq!(fast.doc.occurrences, full.doc.occurrences);
                assert_eq!(fast.doc.assembly, full.doc.assembly);
                assert_eq!(fast.doc.features, full.doc.features);
                assert_eq!(fast.model.resolved_occurrences(), full.model.resolved_occurrences());
                assert_eq!(fast.model.resolved_joints(), full.model.resolved_joints());
                assert_eq!(fast.joint_issues(), full.joint_issues());
                assert_eq!(fast.model.param_errors, full.model.param_errors);
                assert!(fast.model.is_current(&fast.doc));
                assert_eq!(fast.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::CapturePosition { .. })).count(), phase);
            }
        }
        let final_pose = fast.doc.occurrences.clone();
        for command in ["edit.undo", "edit.redo"] {
            fast.execute(command, &json!({})).unwrap();
            full.execute(command, &json!({})).unwrap();
            assert_eq!(fast.doc.occurrences, full.doc.occurrences);
            assert_eq!(fast.doc.features, full.doc.features);
        }
        assert_eq!(fast.doc.occurrences, final_pose);
        let reopened = Session::new(Document::from_json(&fast.doc.to_json_checked().unwrap()).unwrap());
        assert_eq!(reopened.doc.occurrences, final_pose);
        assert_eq!(reopened.model.resolved_occurrences(), fast.model.resolved_occurrences());
        assert!(reopened.joint_issues().is_empty());
    }
}

#[test]
#[ignore = "reports free drag times with 512 jointed parts, with and without a forced solve"]
fn bench_picked_joint_drags() {
    use serde_json::json;
    use std::time::Instant;
    for snap in picked_frames() {
        let scene = || {
            let mut s = picked_scene(&snap);
            let d = s.doc_mut();
            for i in 1..256 {
                let id = 10 + 3 * i;
                let mut j = d.assembly.joints[0].clone();
                (j.id, j.a.occurrence, j.b.occurrence) = (id, id + 1, id + 2);
                for o in [j.a.occurrence, j.b.occurrence] {
                    let mut copy = occurrence(o, 1, 0, o == j.a.occurrence);
                    copy.transform[3][0] = 20.0 * i as f64;
                    d.occurrences.push(copy);
                }
                d.assembly.joints.push(j);
            }
            d.next_id = 1000;
            s.refresh();
            s
        };
        let (mut fast, mut full) = (scene(), scene());
        for capture in [false, true] {
            for s in [&mut fast, &mut full] {
                if capture {
                    s.execute("assemble.begin", &json!({})).unwrap();
                    drag_and_count(s);
                    let sketch = s.doc.features[1].kind.clone();
                    s.doc_mut().add_feature(sketch, None).unwrap();
                    s.refresh();
                }
                // Warm both sessions through the first two moves after a build.
                for _ in 0..2 {
                    drag_and_count(s);
                }
            }
            for step in 0..6 {
                full.joints_settled = None;
                for ordinary in [step % 2 == 0, step % 2 != 0] {
                    let start = Instant::now();
                    let solves = drag_and_count(if ordinary { &mut full } else { &mut fast });
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    assert_eq!(solves, usize::from(ordinary));
                    println!("{} capture={capture} full={ordinary} step={step} ms={ms:.3}", snap["type"]);
                }
                assert_eq!(fast.doc.occurrences, full.doc.occurrences);
                assert_eq!(fast.doc.assembly, full.doc.assembly);
                assert_eq!(fast.model.resolved_occurrences(), full.model.resolved_occurrences());
                assert_eq!(fast.joint_issues(), full.joint_issues());
            }
        }
    }
}

#[test]
fn a_face_found_on_another_component_is_not_a_local_frame() {
    let mut s = picked_scene(&serde_json::json!({"type":"face_center","pick":[0,0,10],"face":"F6:+z"}));
    assert!(s.doc.joint_origins_are_local(&s.model.state()));
    // The root has no bodies of its own. This same face is still found by name.
    s.doc_mut().assembly.joints[0].a.occurrence = 0;
    s.refresh();
    assert!(s.joint_issues().is_empty());
    assert!(!s.doc.joint_origins_are_local(&s.model.state()));
    drag_and_count(&mut s);
    assert_eq!(drag_and_count(&mut s), 1);
}

#[test]
fn a_capture_dimension_driving_an_earlier_face_invalidates_the_solution() {
    use serde_json::json;
    use solidcraft_doc::FeatureKind;
    let scene = || {
        let mut s = picked_scene(&json!({"type":"face_center","pick":[0,0,10],"face":"F6:+z"}));
        s.doc_mut().assembly.joints[0].b.snap = Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None };
        s.refresh();
        s.execute("assemble.begin", &json!({})).unwrap();
        drag_and_count(&mut s);
        let dy = s.doc.features[2].param_names[1].clone();
        if let FeatureKind::Box { height, .. } = &mut s.doc_mut().features[0].kind {
            *height = format!("10 mm + {dy}").into();
        }
        s.refresh();
        s
    };
    let (mut fast, mut full) = (scene(), scene());
    for step in 2..=4 {
        full.joints_settled = None;
        assert_eq!(drag_and_count(&mut full), 1);
        assert_eq!(drag_and_count(&mut fast), 1);
        assert!(fast.model.param_errors.is_empty());
        assert!(fast.joint_issues().is_empty());
        assert_eq!(fast.doc.occurrences, full.doc.occurrences);
        assert_eq!(fast.model.resolved_occurrences(), full.model.resolved_occurrences());
        assert_eq!(fast.occurrence_placement(&[3]).unwrap().local[3][2], 10.0 + f64::from(step));
    }
}

#[test]
fn an_earlier_marker_can_require_the_ordinary_solve() {
    use serde_json::json;
    use solidcraft_doc::FeatureKind;
    let mut s = picked_scene(&json!({"type":"face_center","pick":[0,0,10],"face":"F6:+z"}));
    s.doc_mut().occurrences.push(occurrence(8, 1, 0, false));
    s.doc_mut().next_id = 9;
    s.refresh();
    s.execute("assemble.begin", &json!({})).unwrap();
    s.execute("occurrence.drag", &json!({"path":[8],"at":[0,0,0],"point":[1,0,0]})).unwrap();
    let sketch = s.doc.features[1].kind.clone();
    s.doc_mut().add_feature(sketch, None).unwrap();
    s.refresh();
    drag_and_count(&mut s);
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_some());
    assert!(s.model.capture_joint_geometry(&s.doc).is_some());
    let mut changed = (*s.doc).clone();
    changed.features[3].kind = changed.features[0].kind.clone();
    changed.features[3].component = 1;
    assert!(s.model.capture_joint_geometry(&changed).is_none(), "a jointed part gains a body after marker one");
    let mut closed = (*s.doc).clone();
    let mut parallel = closed.assembly.joints[0].clone();
    parallel.id = closed.next_id;
    closed.assembly.joints.push(parallel);
    assert!(s.model.capture_joint_geometry(&closed).is_none(), "a joint loop can solve before the body exists");
    s.doc_mut().features[2].suppressed = true;
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_none());
    s.doc_mut().features[2].suppressed = false;
    if let FeatureKind::CapturePosition { moves, .. } = &mut s.doc_mut().features[2].kind {
        moves[0].occurrence = 3;
    }
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_none());
    if let FeatureKind::CapturePosition { moves, joints } = &mut s.doc_mut().features[2].kind {
        moves[0].occurrence = 8;
        joints.push(solidcraft_doc::CapturedJoint { joint: 5, values: vec![], exprs: vec![] });
    }
    s.remember_placement(crate::DragProof::Captured);
    assert!(s.captured_drag_inputs().is_none());
}
