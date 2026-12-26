//! `apply_solution` stores the solved design as is (#27894): it used to write it through
//! `doc_mut`, which first copied the whole shared design (the undo step holds it) to overwrite it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::joints;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn part(s: &mut Session, name: &str, grounded: bool) -> u64 {
    let made = run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "component.activate", json!({"component": "root"}));
    made["occurrence"].as_u64().unwrap()
}

fn frame(o: u64) -> Value {
    json!({"occurrence": o, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
}

/// The setup a solve is applied to.
#[derive(Clone, Copy)]
struct Case {
    /// How far (mm along X) the free part is pushed off the place its joint gives it.
    shift: f64,
    adjust_base: bool,
    /// The free part is shown apart by an exploded view (a move not captured, as the view keeps
    /// it), and each part has a recorded move not captured.
    shown: bool,
    /// A handle shares the design, as the command's undo step does.
    shared: bool,
}

const PUSHED: Case = Case { shift: 7.5, adjust_base: false, shown: false, shared: true };

/// A grounded part and a free one held by a rigid joint, set up as `case` says. Returns the
/// session, the design handle (when shared) and the free part.
fn pushed(case: Case) -> (Session, Option<Arc<solidcraft_doc::Document>>, u64) {
    let mut s = Session::default();
    let a = part(&mut s, "HoldA", true);
    let b = part(&mut s, "HoldB", false);
    let r = run(&mut s, "joint.create", json!({"type": "rigid", "name": "Hold", "a": frame(a), "b": frame(b), "flip": true}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    if case.shift != 0.0 {
        let doc = s.doc_mut();
        let o = doc.occurrences.iter_mut().find(|o| o.id == b).unwrap();
        o.transform[3][0] += case.shift;
    }
    if case.shown {
        let mut apart = s.doc.occurrences.iter().find(|o| o.id == b).unwrap().transform;
        apart[3][2] += 20.0;
        s.exploded.insert(b, apart);
        s.pending_moves.insert(b, apart);
        for o in [a, b] {
            let step = serde_json::from_value(json!({"occurrence": o})).unwrap();
            s.pending_move_records.push(crate::PendingMoveRecord { occurrence: o, step, after: apart });
        }
    }
    let shared = case.shared.then(|| s.doc.clone());
    (s, shared, b)
}

/// What `apply_solution` writes (placements, their bases, joint values, the revision and the
/// pending moves), written out so that two floats equal as numbers but not in their bits differ:
/// `Debug` prints each float's shortest exact form (`-0.0` apart from `0.0`). Lists and ordered
/// maps only, so the text doesn't depend on a hash order.
fn state(s: &Session) -> String {
    let d = &s.doc;
    format!("{:?}\n{:?}\n{}\n{:?}\n{:?}\n{:?}", d.occurrences, d.assembly.joints, s.revision, s.pending_moves, s.exploded, s.pending_move_records)
}

/// The two runs end in the same state: the whole design equal, and what was written the same
/// bit for bit.
fn assert_same(new: &Session, old: &Session, at: &str) {
    assert_eq!(new.doc, old.doc, "{at}");
    assert_eq!(state(new), state(old), "{at}");
}

/// The code before the fix: the design stored through `doc_mut`, which copies it when shared.
fn apply_solution_before(s: &mut Session, sol: &joints::Solution, adjust_base: bool) {
    if !sol.world.is_empty() || !sol.placed.is_empty() {
        let mut next = (*s.doc).clone();
        if next.apply_joint_solution(sol) {
            let mut moved = BTreeSet::new();
            let mut follow = Vec::new();
            for (n, o) in next.occurrences.iter_mut().zip(&s.doc.occurrences) {
                if n.id == o.id && n.transform != o.transform {
                    if adjust_base {
                        let next_transform = n.transform;
                        n.adjust_base_for_direct_move(&o.transform, &next_transform);
                    }
                    moved.insert(n.id);
                    if let Some(m) = s.exploded.get(&n.id).filter(|m| s.pending_moves.get(&n.id) == Some(m)) {
                        follow.push((n.id, *m, o.transform, n.transform));
                    }
                } else if n.id != o.id {
                    moved.insert(n.id);
                }
            }
            *s.doc_mut() = next;
            s.revision += 1;
            for (id, shown, before, after) in follow {
                let placed = solidcraft_doc::mat_inverse(&before)
                    .map(|inv| solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&shown, &inv), &after))
                    .filter(solidcraft_doc::is_placement);
                if let Some(placed) = placed {
                    s.pending_moves.insert(id, placed);
                    s.exploded.insert(id, placed);
                }
            }
            let exploded = &s.exploded;
            s.pending_moves.retain(|id, m| !moved.contains(id) || exploded.get(id) == Some(m));
            s.pending_move_records.retain(|r| !moved.contains(&r.occurrence));
        }
    }
}

/// One run: the session after the solve is applied, the copies `doc_mut` made meanwhile, the
/// design handle it started from and the free part.
struct Applied {
    s: Session,
    copies: usize,
    shared: Option<Arc<solidcraft_doc::Document>>,
    b: u64,
}

/// Applies the solution of a fresh solve with the old code, then with the new one.
fn applied(case: Case) -> [Applied; 2] {
    [false, true].map(|new| {
        let (mut s, shared, b) = pushed(case);
        let sol = super::solution(&s, &BTreeMap::new(), joints::Analysis::Placement);
        crate::tests::doc_copies::take();
        if new {
            super::apply_solution(&mut s, &sol, case.adjust_base);
        } else {
            apply_solution_before(&mut s, &sol, case.adjust_base);
        }
        let copies = crate::tests::doc_copies::take();
        Applied { s, copies, shared, b }
    })
}

#[test]
fn a_moving_solution_is_stored_without_copying_the_shared_design_again() {
    let [old, new] = applied(PUSHED);
    assert_eq!(old.copies, 1, "the old code copied the shared design to overwrite it");
    assert_eq!(new.copies, 0, "the new code stores the solved design");
    assert!(!Arc::ptr_eq(&new.s.doc, new.shared.as_ref().unwrap()), "the design moved");
    assert_same(&new.s, &old.s, "the same design, bit for bit");
}

#[test]
fn a_solution_that_moves_nothing_copies_nothing_and_keeps_the_design() {
    for new in [false, true] {
        let (mut s, shared, _) = pushed(Case { shift: 0.0, ..PUSHED });
        let shared = shared.unwrap();
        let sol = super::solution(&s, &BTreeMap::new(), joints::Analysis::Placement);
        let revision = s.revision;
        crate::tests::doc_copies::take();
        if new {
            super::apply_solution(&mut s, &sol, false);
        } else {
            apply_solution_before(&mut s, &sol, false);
        }
        assert_eq!(crate::tests::doc_copies::take(), 0);
        assert!(Arc::ptr_eq(&s.doc, &shared), "the design is the one it was");
        assert_eq!(s.revision, revision);
    }
}

#[test]
fn the_final_state_matches_the_old_code_bit_for_bit_in_every_case() {
    for shift in [0.0, 1e-12, 1e-6, 7.5, -250.0, 1e6] {
        for adjust_base in [false, true] {
            for shown in [false, true] {
                for shared in [false, true] {
                    let [old, new] = applied(Case { shift, adjust_base, shown, shared });
                    let at = format!("shift {shift}, adjust {adjust_base}, shown {shown}, shared {shared}");
                    assert_same(&new.s, &old.s, &at);
                    assert_eq!(new.copies, 0, "{at}");
                }
            }
        }
    }
}

/// The exploded view's placement of the part the solve moves follows it, the moved part's
/// recorded move is dropped and the other part's kept, as before (#25873).
#[test]
fn a_part_shown_apart_follows_the_solve_as_before() {
    let case = Case { shown: true, ..PUSHED };
    let apart = {
        let (s, _, b) = pushed(case);
        s.exploded[&b]
    };
    let [old, new] = applied(case);
    assert_same(&new.s, &old.s, "shown apart");
    let shown = new.s.exploded[&new.b];
    assert_ne!(shown, apart, "the view's placement followed the part");
    assert_eq!(new.s.pending_moves.get(&new.b), Some(&shown), "both maps moved together");
    let kept: Vec<u64> = new.s.pending_move_records.iter().map(|r| r.occurrence).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_ne!(kept[0], new.b, "the moved part's record is dropped");
}

#[test]
fn an_empty_solution_leaves_the_design_alone() {
    let (mut s, shared, _) = pushed(Case { shift: 3.0, ..PUSHED });
    super::apply_solution(&mut s, &joints::Solution::default(), true);
    assert!(Arc::ptr_eq(&s.doc, &shared.unwrap()));
}

/// Prints the copies of the design an applied solve makes, before and after.
#[test]
#[ignore = "prints the counts"]
fn bench_copies_of_the_design_per_applied_solution() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, case) in [
        ("solve moves a part, design shared by the undo step", PUSHED),
        ("same, part shown apart by an exploded view", Case { shown: true, ..PUSHED }),
        ("solve moves a part, design not shared", Case { shared: false, ..PUSHED }),
        ("solve moves nothing", Case { shift: 0.0, ..PUSHED }),
    ] {
        let [old, new] = applied(case);
        println!("| design copies by `doc_mut`, {name} | {} | {} | {} -> {} |", old.copies, new.copies, old.copies, new.copies);
        assert!(new.copies <= old.copies, "{name}");
    }
    let [old, new] = applied(PUSHED);
    assert!(old.copies > new.copies);
}

/// The design is copied only for a solution that moves something (#28896): the code before
/// copied it for each solution that placed anything, then dropped the copy when nothing moved.
#[test]
fn only_a_solution_that_moves_something_copies_the_design() {
    for (shift, copies) in [(0.0, 0), (1e-12, 0), (7.5, 1)] {
        let (mut s, _, _) = pushed(Case { shift, ..PUSHED });
        let sol = super::solution(&s, &BTreeMap::new(), joints::Analysis::Placement);
        assert!(!sol.world.is_empty(), "the code before copied the design for this solution");
        super::solve_counts::take_copies();
        super::apply_solution(&mut s, &sol, false);
        assert_eq!(super::solve_counts::take_copies(), copies, "shift {shift}");
    }
}

/// `joint.rigid_group` solves once for the group it makes as built, and that solve moves no part:
/// it copies the design in none of its solves.
#[test]
fn a_rigid_group_copies_the_design_in_none_of_its_solves() {
    let mut s = Session::default();
    let parts: Vec<u64> = (0..6).map(|i| part(&mut s, &format!("G{i}"), i == 0)).collect();
    for (i, o) in s.doc_mut().occurrences.iter_mut().enumerate() {
        o.transform[3][0] = 10.1 * i as f64;
        o.transform[3][1] = 0.3 * i as f64;
    }
    super::solve_counts::take();
    super::solve_counts::take_copies();
    let r = run(&mut s, "joint.rigid_group", json!({"occurrences": parts}));
    assert_eq!(r["joints"].as_array().map(Vec::len), Some(5), "{r}");
    assert_eq!(super::solve_counts::take(), (1, 0), "one placement solve for the group");
    assert_eq!(super::solve_counts::take_copies(), 0);
}

#[path = "joints_rigid_group_tests.rs"]
mod rigid_group;
