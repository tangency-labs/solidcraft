//! Plugin screens: the face a live-screen plugin (`screen@0.1`) draws its frames on
//! (`Document::plugin_screens`, by plugin id). It is held by the target a face's look holds, so a
//! rebuild that adds, removes or reorders faces finds the same face again, or says it is gone.

use crate::{DocError, Document, ModelBody, ModelState, Result};

/// Where a plugin's screen is now: the body and its face's index.
#[derive(Clone, Copy, Debug)]
pub struct PluginScreen<'a> {
    pub body: &'a ModelBody,
    /// The face's index on the body (its first piece, when a change split it).
    pub face: usize,
}

impl Document {
    /// Where plugin `plugin`'s screen is now. `None`: it has none. An error: its face can't be
    /// found any more (cut away, or its body removed).
    pub fn plugin_screen<'a>(&self, state: &'a ModelState, plugin: &str) -> Option<Result<PluginScreen<'a>>> {
        let target = self.plugin_screens.get(plugin)?;
        let found = || {
            let body = self.anchored_body(state, target).ok_or_else(|| DocError::Unknown(format!("the screen's body `{}` is gone", target.body)))?;
            let (indices, _) = self.anchored_face_indices(state, body, target)?;
            let face = indices.first().copied().ok_or_else(|| DocError::Unknown("the screen's face no longer exists".into()))?;
            Ok(PluginScreen { body, face })
        };
        Some(found())
    }
}
