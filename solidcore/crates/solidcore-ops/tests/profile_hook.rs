//! The ops profile hook (feature `profile`): each ops call gets the kernel's profile of its own
//! work, checked on counts that follow in closed form.
//!
//! A proved cut ([`Contract::Proved`]) of two primitives takes each operand's facing out from
//! the template the primitive was built from (its closed form, `is_outward_primitive`, no
//! volume) and proves its result, which decides the sign of the result's volume once
//! (`mass::enclosure::volume_sign`, one call per decision): a box less a cylinder through it
//! makes 1 decision. No operand and no result holds a blend, so no blend definition is
//! evaluated or solved.
//!
//! A fillet whose trace goes round (tangency-labs/solidcraft#41317) is counted by its passes.
#![cfg(feature = "profile")]
#![allow(clippy::unwrap_used)]

mod common;

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::profile::Counter;
use solidcore_ops::blend::{blend, tangent_chain, Blend, Corners};
use solidcore_ops::boolean::boolean_with;
use solidcore_ops::session::{self, CallProfile};
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp, CheckLevel, Contract};

/// Where `counter` sits in a profile's counter arrays.
fn at(counter: Counter) -> usize {
    Counter::ALL.iter().position(|&c| c == counter).unwrap()
}

/// The call's own totals: its root scope's counter `counter`.
fn total(call: &CallProfile, counter: Counter) -> u64 {
    let root = call.profile.scopes.first().unwrap();
    assert_eq!(root.name, call.call);
    assert_eq!(root.parent, None);
    assert_eq!(root.calls, 1);
    root.counters.get(at(counter)).copied().unwrap()
}

/// The volume-sign decisions in `call`.
fn decisions(call: &CallProfile) -> u64 {
    call.profile
        .summary
        .iter()
        .filter(|s| s.name == "mass::enclosure::volume_sign")
        .map(|s| s.count)
        .sum()
}

/// A plate and a drill running past both its faces.
fn operands() -> (Body, Body) {
    (
        make_box([0.0, 0.0, 0.0], [20.0, 20.0, 10.0]).unwrap(),
        make_cylinder([10.0, 10.0, -1.0], 2.0, 12.0).unwrap(),
    )
}

/// `a` less `b`, proved: the contract that proves the result.
fn cut((a, b): (Body, Body)) -> Body {
    boolean_with(a, b, BooleanOp::Subtract, Contract::Proved)
        .unwrap()
        .unwrap()
}

#[test]
fn a_cut_counts_its_decisions_in_closed_form() {
    let pair = operands();
    let (_, calls) = session::profiled(|| cut(pair));
    assert_eq!(calls.len(), 1, "{calls:?}");
    let call = &calls[0];
    assert_eq!(call.call, "SmApiBoolean");
    assert_eq!(
        decisions(call),
        1,
        "the result's; the operands' come from their templates"
    );
    for c in [
        Counter::Evaluations,
        Counter::Solves,
        Counter::NewtonSteps,
        Counter::NetEvaluations,
        Counter::TracePasses,
    ] {
        assert_eq!(total(call, c), 0, "{c:?}");
    }
}

#[test]
fn each_call_inside_profiled_has_its_own_profile() {
    let (first, second) = (operands(), operands());
    let (body, calls) = session::profiled(|| {
        cut(first);
        cut(second)
    });
    let names: Vec<&str> = calls.iter().map(|c| c.call).collect();
    assert_eq!(names, ["SmApiBoolean", "SmApiBoolean"]);
    // each cut counted alone: the second does not carry the first's decisions
    for call in &calls {
        assert_eq!(decisions(call), 1);
    }
    // outside profiled nothing is collected
    let ((), none) = session::profiled(|| ());
    assert!(none.is_empty());
    body.check(CheckLevel::All).unwrap();
    let ((), after) = session::profiled(|| ());
    assert!(after.is_empty());
}

#[test]
fn a_nested_profiled_returns_its_calls_and_the_outer_one_gets_them_too() {
    let body = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let ((inner, ()), outer) = session::profiled(|| {
        let r = session::profiled(|| body.check(CheckLevel::All).unwrap());
        body.check(CheckLevel::Basic).unwrap();
        (r.1, ())
    });
    assert_eq!(inner.len(), 1);
    assert_eq!(outer.len(), 2);
    assert_eq!(outer[0], inner[0]);
}

/// tangency-labs/solidcraft#41317: a post of radius 5.094 on a disc of radius 13.427, touching the
/// disc's edge from inside. The disc's edge is rounded by 1.5, then the post's foot, whose trace
/// cannot get past the touch: from its third pass on, every pass leaves the curve the one before it
/// left. Such a trace ran on until the eleventh pass found the limit of ten; it ends after the
/// first that repeats. One session on the foot alone, not the blend,
/// whose further tries take most of a minute.
#[test]
fn a_foots_trace_that_repeats_itself_stops_at_the_first_repeat() {
    common::all_fixes();
    let (radius, high, r) = (13.427, 12.168, 1.5);
    let body = boolean_with(
        make_cylinder([0.0; 3], radius, high).unwrap(),
        // (a millionth of a millimetre outside the disc, as drawn in the app)
        make_cylinder([0.0, 8.333_001, high - 1.0], 5.094, 7.566).unwrap(),
        BooleanOp::Union,
        Contract::Proved,
    )
    .unwrap()
    .unwrap();
    // the edges that run on smoothly from those through `points`, within SolidCraft's 2 degrees
    let chain = |points: &[[f64; 3]]| {
        let picks: Vec<usize> = points.iter().map(|&p| common::edge_at(&body, p)).collect();
        tangent_chain(&body, None, &picks, &[], std::f64::consts::PI / 90.0)
            .unwrap()
            .members
    };
    // two opposite points of the disc's edge, which the seam and the post divide (5-12-13)
    let (x, y) = (radius * 5.0 / 13.0, radius * 12.0 / 13.0);
    let rims = chain(&[[-x, -y, high], [x, -y, high]]);
    let sizes = vec![r; rims.len()];
    blend(&body, Blend::Round, &rims, &sizes, &[], Corners::Filled).unwrap();
    let foot = chain(&[[0.0, 8.333_001 - 5.094, high]]);

    let (mut k, mut brep) = common::kernel_copy(&body);
    let foot: Vec<solidcore::EdgeId> = foot
        .iter()
        .map(|&i| *brep.edge_list().get(i).unwrap())
        .collect();
    let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &foot, r, 1, 1, 1.0)
        .unwrap();
    drop(k.take_profile());
    assert!(session.do_fillet(&mut k).is_err(), "it builds now");
    let profile = k.take_profile();
    let traces: Vec<_> = profile
        .scopes
        .iter()
        .filter(|s| s.name == "blend::solver::trace")
        .map(|s| (s.calls, *s.counters.get(at(Counter::TracePasses)).unwrap()))
        .collect();
    let calls: u64 = traces.iter().map(|t| t.0).sum();
    let passes: u64 = traces.iter().map(|t| t.1).sum();
    // four passes, the fourth the third again, and the one that finds the limit
    assert!(
        passes > calls && passes <= 5 * calls,
        "{passes} passes in {calls} traces"
    );
}
