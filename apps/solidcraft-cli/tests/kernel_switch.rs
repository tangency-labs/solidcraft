//! Switching the kernel the designs are built on while the program runs (Preferences' Kernel):
//! the router asks the kernel switched to first, an open design built again is built on it, and
//! switching back to solidcore asks none again. The switch is process-wide: CI runs each test in
//! a process of its own (nextest), and this one puts solidcore back when it ends.

use std::sync::Arc;

use serde_json::json;
use solidcraft_engine::kernel::api::{BackendId, HeldKernel, asked};
use solidcraft_engine::kernel::held_kernel;

/// A kernel that takes no operation: each one it is asked runs on solidcore, counted.
#[derive(Debug)]
struct Elsewhere;

impl HeldKernel for Elsewhere {
    fn backend(&self) -> BackendId {
        BackendId("elsewhere")
    }
}

/// How many boxes the kernel `by` was asked for and did not make.
fn declined(by: &str) -> u64 {
    held_kernel::counts().into_iter().find(|((op, k), _)| op == "box" && k == by).map_or(0, |(_, c)| c.declined)
}

/// Back on solidcore when the test ends, passed or not; held for the test, so the tests here
/// switch one at a time when they share a process (`cargo test`).
struct OnSolidcore(#[expect(dead_code, reason = "held for its drop")] std::sync::MutexGuard<'static, ()>);

impl OnSolidcore {
    fn hold() -> OnSolidcore {
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        OnSolidcore(ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

impl Drop for OnSolidcore {
    fn drop(&mut self) {
        let _ = held_kernel::switch(None);
        asked::offer(Vec::new());
    }
}

#[test]
fn a_design_rebuilds_on_the_kernel_switched_to_and_back_on_solidcore() {
    let _back = OnSolidcore::hold();
    asked::offer(vec![Arc::new(Elsewhere)]);
    assert!(held_kernel::offered().contains(&"elsewhere"));
    let mut s = crate::cli_support::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let faces = |s: &solidcraft_engine::Session| s.model.state().body("Plate").map(|b| b.body.face_count());
    assert_eq!(faces(&s), Some(6));

    held_kernel::switch(Some("elsewhere")).unwrap();
    assert_eq!(held_kernel::first().as_deref(), Some("elsewhere"));
    let before = declined("elsewhere");
    s.rebuild_on_kernel();
    assert!(declined("elsewhere") > before, "the rebuilt box was asked of the kernel switched to");
    assert_eq!(faces(&s), Some(6), "what it does not make solidcore makes, as before");

    held_kernel::switch(None).unwrap();
    assert_eq!(held_kernel::first(), None);
    let before = declined("elsewhere");
    s.rebuild_on_kernel();
    assert_eq!(declined("elsewhere"), before, "back on solidcore, no kernel is asked");
    assert_eq!(faces(&s), Some(6));
    assert!(held_kernel::switch(Some("missing")).is_err(), "a kernel the program was not offered is refused");

    // An empty preference: the kernel the program started with (solidcore alone here), again.
    held_kernel::switch(Some("elsewhere")).unwrap();
    assert!(held_kernel::switch_to_start(), "switched back");
    assert_eq!(held_kernel::first(), None);
    assert!(!held_kernel::switch_to_start(), "already there");
}

/// With the loopback in the build, a design switched to it is built of bodies the loopback holds,
/// and switched back, of solidcore's own again.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_design_rebuilt_on_the_loopback_is_its_and_back_on_solidcore_is_solidcores() {
    let _back = OnSolidcore::hold();
    asked::offer(vec![Arc::new(solidcraft_engine::kernel::loopback::LoopbackKernel)]);
    let mut s = crate::cli_support::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let held_by = |s: &solidcraft_engine::Session| s.model.state().body("Plate").and_then(|b| b.body.held_body().map(|h| h.backend().0));
    assert_eq!(held_by(&s), None);
    held_kernel::switch(Some("loopback")).unwrap();
    s.rebuild_on_kernel();
    assert_eq!(held_by(&s), Some("loopback"));
    held_kernel::switch(None).unwrap();
    s.rebuild_on_kernel();
    assert_eq!(held_by(&s), None);
}

/// The model a design keeps names the kernel route that computed it: saved on solidcore and
/// opened while another kernel is asked first, the design is built again on that kernel, never
/// shown as solidcore's saved model; back on solidcore, the saved model is taken again.
#[test]
fn a_design_saved_on_solidcore_is_built_again_when_opened_on_another_kernel() {
    let _back = OnSolidcore::hold();
    asked::offer(vec![Arc::new(Elsewhere)]);
    let path = std::env::temp_dir().join(format!("solidcraft-kernel-switch-{}.{}", std::process::id(), solidcraft_engine::io::DESIGN_EXT));
    let mut s = crate::cli_support::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    let open = || {
        let mut t = crate::cli_support::session();
        t.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(t.model.state().body("Plate").map(|b| b.body.face_count()), Some(6));
    };

    held_kernel::switch(Some("elsewhere")).unwrap();
    let before = declined("elsewhere");
    open();
    assert!(declined("elsewhere") > before, "opened on another kernel, the box is built again and asked of it");

    held_kernel::switch(None).unwrap();
    let before = declined("elsewhere");
    open();
    assert_eq!(declined("elsewhere"), before, "back on solidcore, no kernel is asked");
    let _ = std::fs::remove_file(&path);
}

/// A design with a kernel of its own runs its commands there, whatever the program is set to: what
/// that kernel does not make is refused and never solidcore's. A design beside it runs on the
/// program's, and one kept on solidcore stays there while the program is on another.
#[test]
fn an_open_design_with_its_own_kernel_runs_there_whatever_the_program_is_set_to() {
    use solidcraft_engine::doc::kernel_stamp::RunsOn;
    let _back = OnSolidcore::hold();
    let own = |kernel: held_kernel::WorkKernel| {
        let mut s = crate::cli_support::session();
        Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(kernel);
        s
    };
    let make = |s: &mut solidcraft_engine::Session| s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
    let faces = |s: &solidcraft_engine::Session| s.model.state().body("Plate").map(|b| b.body.face_count());

    let mut elsewhere = own(held_kernel::WorkKernel::only(Arc::new(Elsewhere)));
    let before = declined("elsewhere");
    let refused = make(&mut elsewhere).map_err(|e| e.to_string());
    assert!(refused.as_ref().is_err_and(|e| e.contains("elsewhere")), "{refused:?}");
    assert!(declined("elsewhere") > before, "it was asked");
    assert_eq!(faces(&elsewhere), None, "solidcore did not make it instead");

    let before = declined("elsewhere");
    let mut beside = crate::cli_support::session();
    make(&mut beside).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((faces(&beside), declined("elsewhere")), (Some(6), before), "the design beside it is solidcore's");

    asked::offer(vec![Arc::new(Elsewhere)]);
    held_kernel::switch(Some("elsewhere")).unwrap();
    let mut kept = own(held_kernel::WorkKernel::solidcore());
    make(&mut kept).unwrap_or_else(|e| panic!("{e}"));
    kept.rebuild_on_kernel();
    assert_eq!((faces(&kept), declined("elsewhere")), (Some(6), before), "kept on solidcore while the program is on another");
}
