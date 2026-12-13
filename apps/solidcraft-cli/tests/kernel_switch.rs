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
    let mut s = solidcraft_engine_app::session();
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
    let mut s = solidcraft_engine_app::session();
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
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    let open = || {
        let mut t = solidcraft_engine_app::session();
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
