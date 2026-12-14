//! What a data source may use of the app's host. Built from the app's services when the hub makes
//! its sources, and cloned into each source that needs it.

/// The host's services a source may use. Everything in it must be `Clone + Send + Sync`, so a
/// source can be used on a worker thread. The folder source needs none; a source that reaches the
/// network (the Workshop, Git, S3) adds its service here.
#[derive(Clone, Default)]
pub struct SourceContext {}

impl SourceContext {
    pub(crate) fn from_app(_app: &crate::SolveApp) -> Self {
        SourceContext {}
    }
}
