//! What a data source may use of the app's host: its network access, its keychain. Built from the
//! app's services when the hub makes its sources, and cloned into each source that needs it.

use std::path::PathBuf;

/// The host's services a source may use. Everything in it is `Clone + Send + Sync`, so a source
/// can be used on a worker thread.
#[derive(Clone, Default)]
pub struct SourceContext {
    /// The Workshop's HTTPS GET (workshop.solidcraft.io only, signature headers kept); `None`
    /// where the app has no network service (the browser, tests).
    pub workshop_get: Option<crate::workshop::HttpGet>,
    /// Where the highest Workshop index sequence seen is kept, so a replayed older index is
    /// refused here as for a link.
    pub workshop_sequence: Option<PathBuf>,
}

impl SourceContext {
    pub(crate) fn from_app(app: &crate::SolveApp) -> Self {
        SourceContext { workshop_get: app.services.workshop_get.clone(), workshop_sequence: crate::workshop::sequence_file() }
    }
}
