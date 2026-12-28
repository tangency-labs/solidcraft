//! Blends on scx through the router, against closed forms and against solidcore.
//! `cargo test -p solidcraft-kernel-scx --test blend -- --nocapture`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::sync::Arc;

use solidcraft_kernel::scx::{NAME, ScxKernel};
use solidcraft_kernel::{Body, ChamferSide, FilletTurn, held_kernel};
use solidcraft_kernel_api::Vec3;
use solidcraft_math::det::DetMath as _;

fn on_scx(b: &Body) -> bool {
    b.held_body().is_some_and(|h| h.backend().0 == NAME)
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1.0)
}

const BOX: f64 = 60.0 * 40.0 * 25.0;

fn block() -> Body {
    solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0)).unwrap()
}

/// `make` on scx and on solidcore: the scx body (which scx must hold) and both volumes.
fn both(make: impl Fn() -> Body) -> (Body, f64, f64) {
    let core = make().volume_at(1e-9).unwrap();
    let scx = held_kernel::with(Arc::new(ScxKernel), &make);
    assert!(on_scx(&scx), "scx holds the result; fallbacks: {:?}", held_kernel::unported_counts());
    let vs = scx.volume_at(1e-9).unwrap();
    (scx, vs, core)
}

#[test]
fn one_edge_round_is_the_closed_form() {
    let r = 5.0;
    let (made, vol, core) = both(|| solidcraft_kernel::fillet(&block(), &[v(30.0, 0.0, 25.0)], r).unwrap());
    let truth = BOX - (1.0 - PI / 4.0) * r * r * 60.0;
    println!("round: scx {vol:.6}, solidcore {core:.6}, truth {truth:.6}");
    assert!(close(vol, truth, 1e-6));
    let h = made.history().expect("history");
    assert!(h.faces.iter().any(|f| f.origins.iter().any(|o| matches!(o, solidcraft_kernel::history::FaceOrigin::Edge { .. }))), "{:#?}", h.faces);
}

#[test]
fn three_rounds_at_a_corner_match_solidcore() {
    let picks = [v(30.0, 0.0, 25.0), v(0.0, 20.0, 25.0), v(0.0, 0.0, 12.5)];
    let (made, vol, core) = both(|| solidcraft_kernel::fillet(&block(), &picks, 4.0).unwrap());
    println!("corner: scx {vol:.6} ({} faces), solidcore {core:.6}", made.face_count());
    assert!(close(vol, core, 1e-5));
}

#[test]
fn equal_chamfer_is_the_closed_form() {
    let d = 3.0;
    let (_, vol, core) = both(|| solidcraft_kernel::chamfer(&block(), &[v(30.0, 0.0, 25.0)], d).unwrap());
    assert!(close(vol, BOX - 0.5 * d * d * 60.0, 1e-6), "{vol} vs {core}");
    let (_, vol, _) = both(|| solidcraft_kernel::chamfer_carrying_face(&block(), &[v(30.0, 0.0, 25.0)], d).unwrap());
    assert!(close(vol, BOX - 0.5 * d * d * 60.0, 1e-6));
}

#[test]
fn two_sided_chamfer_takes_the_first_distance_on_the_top() {
    let (d1, d2) = (2.0, 5.0);
    let make = || solidcraft_kernel::chamfer_sides(&block(), &[v(30.0, 0.0, 25.0)], d1, ChamferSide::Distance(d2), false).unwrap();
    let (made, vol, core) = both(make);
    assert!(close(vol, BOX - 0.5 * d1 * d2 * 60.0, 1e-6), "{vol} vs {core}");
    // d1 along the top (y from 0 to 2), d2 down the front (z from 25 to 20): the front face's
    // top edge is at z = 20.
    let core_body = make();
    let top = |b: &Body| {
        (0..b.vertex_count()).filter_map(|i| b.vertex_point(i)).filter(|p| p.y.abs() < 1e-6).map(|p| p.z).fold(f64::NEG_INFINITY, f64::max)
    };
    assert!(close(top(&made), top(&core_body), 1e-9), "{} vs {}", top(&made), top(&core_body));
    let angle = PI / 6.0;
    let (_, vol, core) = both(|| solidcraft_kernel::chamfer_sides(&block(), &[v(30.0, 0.0, 25.0)], d1, ChamferSide::Angle(angle), true).unwrap());
    assert!(close(vol, core, 1e-6), "{vol} vs {core}");
}

#[test]
fn rounds_at_their_own_radii() {
    let picks = [v(30.0, 0.0, 25.0), v(30.0, 40.0, 0.0)];
    let (_, vol, core) = both(|| solidcraft_kernel::fillet_each(&block(), &picks, &[3.0, 6.0], FilletTurn::Mitre).unwrap());
    let truth = BOX - (1.0 - PI / 4.0) * (9.0 + 36.0) * 60.0;
    assert!(close(vol, truth, 1e-6), "{vol} vs {truth} (solidcore {core})");
}

#[test]
fn removing_fillet_gives_no_gone_picks() {
    held_kernel::with(Arc::new(ScxKernel), || {
        let (b, gone) = solidcraft_kernel::fillet_removing(&block(), &[v(30.0, 0.0, 25.0)], 5.0, FilletTurn::Auto).unwrap();
        assert!(on_scx(&b));
        assert!(gone.is_empty());
    });
}

/// A radius larger than the faces allow is refused (and solidcore refuses it too, as too large).
#[test]
fn too_large_is_refused() {
    held_kernel::with(Arc::new(ScxKernel), || {
        let e = solidcraft_kernel::fillet(&block(), &[v(30.0, 0.0, 25.0), v(30.0, 40.0, 25.0)], 30.0);
        assert!(e.is_err(), "a 30 mm round on a 40 mm wide top cannot build");
    });
}

/// The same two rounds of 30 keeping the far edges of the sides, which are 25 high (behaviour decision 214,
/// scx PF7336). Each ball touches the top `c = sqrt(30^2 - 5^2)` in from its side and passes through that
/// side's floor edge, 5 in from tangency, so at `u` from the touching line it takes `30 - sqrt(30^2 - u^2)`
/// off the top: nothing at `u = 0`, 25 at `u = c`. The two meet in a ridge over the middle, 20 in,
/// so each takes `int_{c-20}^c`. Rolling past the sides, no radius over 20 fits: the refusal names 20.
#[test]
fn two_rounds_too_large_to_roll_past_build_keeping_the_sides_far_edges() {
    use solidcraft_kernel::{FilletOverflow, fillet_overflow_scope};
    let c = 875.0_f64.sqrt();
    let under = |u: f64| 0.5 * (u * (900.0 - u * u).sqrt() + 900.0 * (u / 30.0).det_asin());
    let taken = 20.0 * 30.0 - (under(c) - under(c - 20.0));
    let truth = BOX - 2.0 * 60.0 * taken;
    assert!((truth - 38_761.018_9).abs() < 1e-3, "{truth}");
    held_kernel::with(Arc::new(ScxKernel), || {
        let picks = [v(30.0, 0.0, 25.0), v(30.0, 40.0, 25.0)];
        let rolled = {
            let _past = fillet_overflow_scope(FilletOverflow::RollPast);
            solidcraft_kernel::fillet(&block(), &picks, 30.0).unwrap_err().to_string()
        };
        assert!(rolled.contains("20"), "{rolled}");
        let _keep = fillet_overflow_scope(FilletOverflow::KeepEdges);
        let made = solidcraft_kernel::fillet(&block(), &picks, 30.0).unwrap();
        assert!(made.validity().is_empty(), "{:?}", made.validity());
        let vol = made.volume_at(1e-9).unwrap();
        assert!((vol - truth).abs() < 1e-6 * truth, "{vol}, not {truth}");
    });
}
