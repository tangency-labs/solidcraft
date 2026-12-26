// The root of each engine test binary includes this file (`include!`), so its tests name these as
// `crate::session()` and so on. Every session a test makes comes from here: the commands of the
// family crates (crates/engine-*) are installed first (`solidcraft_engine_app::install`), and a
// command lookup before that panics.

/// Installs the command families, and keeps this process's reused imports and the models it keeps for
/// designs it opened in a folder of its own: the engine's `cfg!(test)` is false in a test binary of
/// this crate, so without it every run writes its imports into the per-user data folder, and a design
/// another test process opened by its path would be taken as this build kept it, passing over the model
/// saved in its file (APP-33). The first call wins; later calls change nothing.
#[allow(dead_code)]
fn install_commands() {
    solidcraft_engine_app::install();
    solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-engine-test-imports-{}", std::process::id())));
}

/// [`solidcraft_engine::Session::default`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session() -> solidcraft_engine::Session {
    install_commands();
    solidcraft_engine::Session::default()
}

/// [`solidcraft_engine::Session::new`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session_new(doc: solidcraft_doc::Document) -> solidcraft_engine::Session {
    install_commands();
    solidcraft_engine::Session::new(doc)
}

/// [`solidcraft_engine::Session::opened_at`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session_opened_at(
    doc: solidcraft_doc::Document,
    saved: Option<&solidcraft_doc::SavedModel>,
    path: Option<&str>,
) -> solidcraft_engine::Session {
    install_commands();
    solidcraft_engine::Session::opened_at(doc, saved, path)
}
