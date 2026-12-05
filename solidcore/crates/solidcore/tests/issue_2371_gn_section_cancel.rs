//! #2371: the G^n section round (the curvature fillet, WR-685) polls the kernel's [`CancelToken`] (#2136) in the loops it spends its time in:
//! the stations, the certificate's spans, pieces and Krawczyk steps, and the skin.
//!
//! - A token that never fires leaves every result bit for bit as without one (the
//!   volume, every vertex and the faces' points).
//! - A token fired before the call, or from another thread while the boss root's
//!   order-2 round certifies its spans (4 min uncancelled in the difftest profile, a
//!   227-span certificate), turns the call into `Err(Cancelled)`, never `Ok`, and the call
//!   returns soon after the cancel.
//!   The cancel is returned by the section's own check point: before #2371 the
//!   solver's trace absorbed it (`c4_trace` passed only `Unported` through), so the
//!   round ran on for minutes to the corners' check.
//!
//! Expected values: the uncancelled results are compared with themselves (no token
//! against a token that never fires), and were checked against main's bit for bit when
//! this test was written (see #2373).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::boolean::api_brep::boolean_union;
use solidcore::error::SolidError;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::vector2d::Point2;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::face::p2 as face;
use solidcore::topology::{vertex, EdgeId, FaceId};
use solidcore::{Brep, CancelToken, Kernel, Result};

fn box_40_30_20(k: &mut Kernel) -> Result<Brep> {
    create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0)
}

fn boss_on_plate(k: &mut Kernel) -> Result<Brep> {
    let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0)?;
    let boss = create_cylinder(k, Point3::new(30.0, 20.0, 10.0), 8.0, 10.0)?;
    boolean_union(k, plate, boss)
}

fn pipe_on_plate(k: &mut Kernel) -> Result<Brep> {
    let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0)?;
    let mut pipe = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 10.0, 60.0)?;
    let pl = Axis2Placement::new(
        Point3::new(0.0, 20.0, 16.0),
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    solidcore::topology::brep::p5::transform(k, &mut pipe, &pl, None, false)?;
    boolean_union(k, plate, pipe)
}

const BOSS_ROOT: [f64; 3] = [
    30.0 + 4.0 * std::f64::consts::SQRT_2,
    20.0 + 4.0 * std::f64::consts::SQRT_2,
    10.0,
];

fn pick(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let q = Point3::new(p[0], p[1], p[2]);
    let mut best = (0.1f64, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance <= best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.unwrap_or_else(|| panic!("no edge near {p:?}"))
}

/// The result's bits: its volume, every vertex, and each face's surface on a 5 x 5 grid
/// of its domain.
fn fingerprint(k: &Kernel, b: &mut Brep) -> Vec<u64> {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    let mut bits = vec![brep_volume(k, b, 1e-7, &attrs).unwrap().to_bits()];
    for &v in b.vertex_list() {
        let p = vertex::point(b, v).unwrap();
        bits.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
    }
    let ids: Vec<FaceId> = b.faces().ids().collect();
    for f in ids {
        let Some(srf) = face::surface(b, f).unwrap() else {
            continue;
        };
        let dom = srf.natural_uv_domain_with_nurb(k).unwrap();
        for i in 0..5 {
            for j in 0..5 {
                let u = dom.min().x + (dom.max().x - dom.min().x) * f64::from(i) / 4.0;
                let v = dom.min().y + (dom.max().y - dom.min().y) * f64::from(j) / 4.0;
                let p = srf.evaluate_point(k, Point2::new(u, v)).unwrap();
                bits.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
            }
        }
    }
    bits
}

type Build = fn(&mut Kernel) -> Result<Brep>;

/// A blend's `fillet_edges` arguments: cross-section type, continuity, thumbweight.
type Blend = (u32, u32, f64);

/// The order-2 and order-3 G^n section rounds (`SM_FSG_BLEND_CURVE`).
const GN2: Blend = (2, 2, 0.0);
const GN3: Blend = (2, 3, 0.0);
/// The circular round.
const ROUND: Blend = (1, 1, 1.0);

/// The case's model, built without a token, and its blend's result with `token`.
fn round(
    build: Build,
    at: [f64; 3],
    r: f64,
    blend: Blend,
    token: Option<CancelToken>,
) -> (Kernel, Brep, Result<()>) {
    let mut k = Kernel::default();
    let mut b = build(&mut k).unwrap();
    let e = pick(&k, &b, at);
    if let Some(t) = token {
        k.set_cancel_token(t);
    }
    let (xsect, continuity, w) = blend;
    let made = fillet_edges(&mut k, &mut b, &[e], r, xsect, continuity, w);
    (k, b, made)
}

fn is_cancelled(r: &Result<()>) -> bool {
    matches!(r, Err(SolidError::Cancelled { .. }))
}

/// Without a token and with one that never fires: the same status, and for a built blend
/// the same result, bit for bit.
fn assert_unfired_is_identical(build: Build, at: [f64; 3], r: f64, blend: Blend) {
    let (k0, mut b0, made0) = round(build, at, r, blend, None);
    let (k1, mut b1, made1) = round(build, at, r, blend, Some(CancelToken::new()));
    assert_eq!(made0, made1, "the statuses differ");
    if std::env::var_os("ISSUE_2371_PRINT").is_some() {
        eprintln!("ISSUE_2371 at={at:?} blend={blend:?} status={made0:?}");
    }
    made0.expect("the round builds");
    let (f0, f1) = (fingerprint(&k0, &mut b0), fingerprint(&k1, &mut b1));
    if std::env::var_os("ISSUE_2371_PRINT").is_some() {
        eprintln!("ISSUE_2371 at={at:?} blend={blend:?} bits={f0:x?}");
    }
    assert_eq!(f0, f1, "an unfired token changed the result");
}

#[test]
fn an_unfired_token_leaves_the_box_edge_rounds_bit_for_bit() {
    let edge = [20.0, 30.0, 20.0];
    for blend in [GN2, GN3, ROUND] {
        assert_unfired_is_identical(box_40_30_20, edge, 3.0, blend);
    }
}

#[test]
fn an_unfired_token_leaves_the_pipe_root_rounds_bit_for_bit() {
    let edge = [30.0, 28.0, 10.0];
    for blend in [GN2, ROUND] {
        assert_unfired_is_identical(pipe_on_plate, edge, 2.0, blend);
    }
}

#[test]
fn a_token_fired_before_the_call_cancels_the_gn_round() {
    let token = CancelToken::new();
    token.cancel();
    let (_, _, made) = round(box_40_30_20, [20.0, 30.0, 20.0], 3.0, GN2, Some(token));
    assert!(is_cancelled(&made), "{made:?}");
}

/// The boss root's order-2 round, cancelled from another thread once the live run has
/// reached `wait_polls` polls (0: immediately at start): `Err(Cancelled)`, the time from
/// the cancel to the return, and the check point's operation.
#[cfg(not(target_arch = "wasm32"))]
fn cancel_boss_root_at_polls(wait_polls: u64) -> Option<(std::time::Duration, &'static str)> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;
    let mut k = Kernel::default();
    let mut b = boss_on_plate(&mut k).unwrap();
    let e = pick(&k, &b, BOSS_ROOT);
    let token = CancelToken::after_polls(u64::MAX);
    let token_thread = token.clone();
    k.set_cancel_token(token);
    let done = Arc::new(AtomicBool::new(false));
    let done_thread = Arc::clone(&done);
    let (start_tx, start_rx) = std::sync::mpsc::channel::<()>();
    let canceller = std::thread::spawn(move || {
        start_rx.recv().unwrap();
        while !done_thread.load(Ordering::Acquire) && token_thread.polls().unwrap_or(0) < wait_polls
        {
            std::thread::yield_now();
        }
        token_thread.cancel();
        Instant::now()
    });
    start_tx.send(()).unwrap();
    let made = fillet_edges(&mut k, &mut b, &[e], 2.0, 2, 2, 0.0);
    let returned = Instant::now();
    done.store(true, Ordering::Release);
    let cancelled_at = canceller.join().unwrap();
    if made.is_ok() && cancelled_at > returned {
        // a faster build finished the round before the cancel: nothing to cancel
        return None;
    }
    let Err(SolidError::Cancelled { operation }) = made else {
        panic!("the cancelled round returned {made:?} (after {wait_polls} polls)");
    };
    Some((returned.saturating_duration_since(cancelled_at), operation))
}

#[test]
fn a_counting_token_stops_inside_fillet_section_without_being_absorbed() {
    // Measure the uncancelled poll count of the boss root's order-2 round once: poll counts
    // depend only on the input geometry, never on wall time or runner load (#25793).
    let counting = CancelToken::after_polls(u64::MAX);
    let (_, _, built) = round(boss_on_plate, BOSS_ROOT, 2.0, GN2, Some(counting.clone()));
    built.expect("the uncancelled boss root round builds");
    let total = counting.polls().expect("counting token tracks polls");
    assert!(total >= 10, "expected nontrivial poll count, got {total}");

    // During the section build (~5%–30% of the round's polls; post-section trim/tessellation
    // runs later in CurveCache::tessellate), cancelling must return straight from
    // `blend::fillet_section::` at the exact poll that fired, proving no status-ignoring
    // helper (such as `c4_trace`) absorbs the cancel.
    for limit in [total / 10, total / 5] {
        let token = CancelToken::after_polls(limit);
        let (_, _, made) = round(boss_on_plate, BOSS_ROOT, 2.0, GN2, Some(token.clone()));
        let Err(SolidError::Cancelled { operation }) = made else {
            panic!("expected Cancelled at poll {limit}/{total}, got {made:?}");
        };
        assert!(
            operation.starts_with("blend::fillet_section::"),
            "cancelled at poll {limit}/{total}, expected blend::fillet_section::*, got {operation}"
        );
        assert_eq!(
            token.polls(),
            Some(limit),
            "cancel at poll {limit}/{total} ({operation}) was not returned on the firing poll"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_token_fired_from_another_thread_stops_the_boss_root_round_soon() {
    // Measure the round's poll count so the canceller triggers from the cancelled run's own
    // progress rather than a wall-clock sleep measured on a separate run (#25793).
    let counting = CancelToken::after_polls(u64::MAX);
    let (_, _, built) = round(boss_on_plate, BOSS_ROOT, 2.0, GN2, Some(counting.clone()));
    built.expect("the uncancelled boss root round builds");
    let total = counting.polls().expect("counting token tracks polls");

    // 0 fires as soon as the call starts: the round cannot finish first, so it must cancel.
    // Later poll thresholds trigger mid-flight on the live run; because OS thread scheduling
    // is asynchronous, any polled check point is valid so long as cancellation returns soon.
    for wait_polls in [0, total / 10, total / 4, total / 2] {
        let made = cancel_boss_root_at_polls(wait_polls);
        assert!(
            wait_polls != 0 || made.is_some(),
            "the round finished before an immediate cancel"
        );
        let Some((stop, at)) = made else {
            eprintln!("ISSUE_2371 done before the cancel at {wait_polls}/{total} polls");
            continue;
        };
        eprintln!(
            "ISSUE_2371 cancelled after {wait_polls}/{total} polls: returned {stop:?} after the cancel, at {at}"
        );
        assert!(
            stop < std::time::Duration::from_secs(5),
            "returned {stop:?} after the cancel (at {at})"
        );
        assert!(!at.is_empty(), "cancelled operation name must not be empty");
    }
}
