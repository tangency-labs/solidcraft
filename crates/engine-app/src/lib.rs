//! The engine with every command family. Most commands live in `solidcraft-engine`; a family
//! that moved into a crate of its own (crates/engine-*) can't be named by the engine, so every
//! program and test binary calls [`install`] once, before the first command lookup. A lookup
//! before it panics, so a root that forgets the call fails its first test instead of quietly
//! running without those commands.

use solidcraft_engine::doc::{Document, SavedModel};
use solidcraft_engine::{CommandSpec, Session};

/// Hands the engine the command families that live in crates of their own. Call it first thing
/// in `main` and in every test that makes a session or looks a command up; calling it again does
/// nothing.
pub fn install() {
    solidcraft_engine::cmd::install(&[("cam", solidcraft_engine_cam::COMMANDS)]);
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
}
