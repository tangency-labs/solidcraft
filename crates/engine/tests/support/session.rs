// The root of each engine test binary includes this file (`include!`), so its tests name these as
// `crate::session()` and so on. Every session a test makes comes from here: the commands of the
// family crates (crates/engine-*) are installed first (`solidcraft_engine_app::install`), and a
// command lookup before that panics.

/// Before every session: the commands, and an import cache of this process's own. In the user's
/// folder a test could take the model that another test, or the app, kept for the same design
/// (#39097).
fn install() {
    solidcraft_engine_app::install();
    solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-engine-test-imports-{}", std::process::id())));
}

/// [`solidcraft_engine::Session::default`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session() -> solidcraft_engine::Session {
    install();
    solidcraft_engine::Session::default()
}

/// [`solidcraft_engine::Session::new`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session_new(doc: solidcraft_doc::Document) -> solidcraft_engine::Session {
    install();
    solidcraft_engine::Session::new(doc)
}

/// [`solidcraft_engine::Session::opened_at`], with every command family installed.
#[allow(dead_code)]
pub(crate) fn session_opened_at(
    doc: solidcraft_doc::Document,
    saved: Option<&solidcraft_doc::SavedModel>,
    path: Option<&str>,
) -> solidcraft_engine::Session {
    install();
    solidcraft_engine::Session::opened_at(doc, saved, path)
}
