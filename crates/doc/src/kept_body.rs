//! The bodies a design keeps as they were saved: opening adds two features for a body this version
//! builds differently, a Remove that takes the rebuilt body away and a base feature that brings the
//! saved one in (the engine's `open_saved_model`), and `timeline.use_rebuilt` deletes them.

use crate::{Document, FeatureKind};

/// A body kept as it was saved, in a design's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptBody {
    /// The base feature that brings the saved body in.
    pub base: u64,
    /// The Remove feature that takes the rebuilt body away; `None` when the design no longer
    /// built the body, so there is no rebuilt one to use.
    pub remove: Option<u64>,
    /// The body's name now.
    pub body: String,
    /// The rebuilt body's name in the features before.
    pub rebuilt: String,
}

/// The bodies `doc` keeps as they were saved, in history order, suppressed features left out. Known
/// by how opening adds them, since designs saved by earlier versions hold them
/// with no other mark: a base feature called `<body> Saved Model`, or one that was renamed and still
/// follows its `Remove <body>`.
pub fn kept_as_saved(doc: &Document) -> Vec<KeptBody> {
    let mut out = Vec::new();
    for (i, f) in doc.features.iter().enumerate() {
        let FeatureKind::Import { file, step, components, records, body_index: None, .. } = &f.kind else { continue };
        let [body] = f.body_names.as_slice() else { continue };
        if f.suppressed || !components.is_empty() || (records.is_none() && step.is_empty()) {
            continue;
        }
        let called = f.name.strip_prefix(file.as_str()).is_some_and(|rest| rest.starts_with(" Saved Model"));
        // What the feature at `at` removes of this body; its pieces are listed with it.
        let removed = |at: usize| {
            let g = doc.features.get(at).filter(|g| !g.suppressed)?;
            let FeatureKind::Remove { bodies, .. } = &g.kind else { return None };
            let names = || bodies.iter().map(|b| b.0.as_str());
            // The rebuilt body may have been renamed since, with the history rolled back to it.
            let only = || names().next().filter(|_| called && bodies.len() == 1);
            let name = names().find(|b| b == body).or_else(|| names().find(|b| b == file)).or_else(only)?;
            Some((g.id, name.to_string(), g.name.strip_prefix("Remove ").is_some_and(|rest| rest.starts_with(file.as_str()))))
        };
        let remove = i.checked_sub(1).and_then(removed).filter(|(_, _, named)| called || *named);
        // `body.remove_history` adds the same two features and calls the base `<body> Base`.
        if !called && (remove.is_none() || f.name.strip_prefix(file.as_str()).is_some_and(|rest| rest.starts_with(" Base"))) {
            continue;
        }
        let (remove, rebuilt) = remove.map_or_else(|| (None, file.clone()), |(id, name, _)| (Some(id), name));
        out.push(KeptBody { base: f.id, remove, body: body.clone(), rebuilt });
    }
    out
}
