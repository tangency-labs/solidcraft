//! The engine with every command family. Most commands live in `solidcraft-engine`; a family
//! that moved into a crate of its own (crates/engine-*) can't be named by the engine, so every
//! program calls [`install`] once, before the first command lookup. A lookup before it panics, so
//! a program that forgets the call fails at once instead of quietly running without those
//! commands. Test binaries get the call for free: a crate that lists this one under
//! `[dev-dependencies]` with the `test-support` feature has [`install`] run when the binary loads.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use solidcraft_engine::doc::{Document, SavedModel};
use solidcraft_engine::{CommandSpec, Session};

/// Hands the engine the command families that live in crates of their own. Call it first thing
/// in `main`; tests needn't (the `test-support` feature calls it at load). Calling it again does
/// nothing.
pub fn install() {
    solidcraft_engine::cmd::install(&[("cam", solidcraft_engine_cam::COMMANDS)]);
}

/// Test binaries: [`install`] runs when the binary loads, before the test harness starts, so no
/// test has to remember the call and a test that makes a session or looks a command up directly
/// still sees every family. Only the `test-support` feature brings it in, and only
/// `[dev-dependencies]` turn that on, so the programs we ship still panic at their first lookup
/// when their `main` skips [`install`].
///
/// The loader runs the functions listed in its start-up section (`.init_array` on ELF,
/// `__mod_init_func` on Mach-O, `.CRT$XCU` on Windows) before `main`; `#[used]` keeps the entry
/// when nothing names it. On any other target nothing runs early and a lookup without
/// [`install`] panics as it does in a program.
#[cfg(feature = "test-support")]
#[allow(unsafe_code)]
mod install_at_load {
    extern "C" fn install_at_load() {
        super::install();
    }

    #[used]
    #[cfg_attr(
        any(
            target_os = "linux",
            target_os = "android",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly",
            target_os = "illumos"
        ),
        unsafe(link_section = ".init_array")
    )]
    #[cfg_attr(target_vendor = "apple", unsafe(link_section = "__DATA,__mod_init_func"))]
    #[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
    static INSTALL_AT_LOAD: extern "C" fn() = install_at_load;
}

/// [`Session::default`], with every command family installed first: for tests and tools that make
/// a session without a program's `main` (or `SolveApp::new`) having called [`install`].
pub fn session() -> Session {
    install();
    Session::default()
}

/// [`Session::new`], with every command family installed first.
pub fn session_new(doc: Document) -> Session {
    install();
    Session::new(doc)
}

/// [`solidcraft_engine::command_specs`], with every command family installed first.
pub fn command_specs() -> Vec<&'static CommandSpec> {
    install();
    solidcraft_engine::command_specs()
}

/// [`solidcraft_engine::find_command`], with every command family installed first.
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    install();
    solidcraft_engine::find_command(id)
}

/// [`Session::opened_at`], with every command family installed first.
pub fn session_opened_at(doc: Document, saved: Option<&SavedModel>, path: Option<&str>) -> Session {
    install();
    Session::opened_at(doc, saved, path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_family_is_found_after_install() {
        super::install();
        super::install();
        let cam = solidcraft_engine::cmd::find_command("solid.cam").expect("solid.cam is installed");
        assert_eq!(cam.label, "Lift Cam");
        let ids: Vec<&str> = solidcraft_engine::cmd::command_specs().iter().map(|c| c.id).collect();
        let at = ids.iter().position(|id| *id == "solid.cam").expect("solid.cam is listed");
        // Toolbar order is unchanged: Lift Cam still sits between the features and the cell grid.
        assert!(at > 0 && at + 1 < ids.len());
    }

    #[test]
    fn value_path_deserializer_reports_contract_paths_on_real_commands() {
        use serde_json::json;
        use solidcraft_engine::schema::check::issues;

        // End-to-end contract checks on real registered commands (including `located` & `whole`).
        crate::install();
        assert_eq!(issues("solid.box", &json!({"length": 10, "width": 10, "height": 10})), Vec::new());
        let bad_box = issues("solid.box", &json!({"length": 10, "width": true, "height": 10}));
        assert!(!bad_box.is_empty());
        assert_eq!(bad_box[0].path, "width");

        let bad_save = issues("file.save_as", &json!({"path": 5}));
        assert!(!bad_save.is_empty());
        assert_eq!(bad_save[0].path, "path");

        let bad_extrude = issues("solid.extrude", &json!({"distance": "10", "thin": "yes"}));
        assert!(!bad_extrude.is_empty());
        assert_eq!(bad_extrude[0].path, "thin");

        let bad_nested = issues("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, true, 0]}));
        assert!(!bad_nested.is_empty());
        assert_eq!(bad_nested[0].path, "corner");
    }
}
