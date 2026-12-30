//! The model a newer version saved with a design, in a form this version can't read, kept as the
//! bytes it is.
//!
//! A design file keeps the shapes of its bodies beside its timeline. A newer version may write them
//! in a form of its own. This version then rebuilds the design from its steps, and must not throw
//! the saved shapes away when it saves: as long as the design still builds what they show, saving
//! writes them back ([`Document::newer_model_stands`]). They are no part of what the design is.

use std::sync::Arc;

use crate::Document;
use crate::blob::Blob;

/// A saved model this version can't read.
#[derive(Clone, Debug)]
pub struct NewerModel {
    /// The version of SolidCraft that saved it, as the file says it.
    pub app: String,
    /// What the file calls its form.
    pub format: String,
    /// What it names the design by that it was saved with, where it does.
    pub document: Option<String>,
    pub manifest: Blob,
    pub payload: Blob,
    /// The design as it was opened, which these shapes belong to.
    opened: Option<Arc<Document>>,
}

impl NewerModel {
    pub fn new(app: String, format: String, document: Option<String>, manifest: Blob, payload: Blob) -> Self {
        Self { app, format, document, manifest, payload, opened: None }
    }
}

impl Document {
    /// Have this design carry `model`, which belongs to `opened`: this design as it was opened.
    pub fn keep_newer_model(&mut self, model: &NewerModel, mut opened: Document) {
        opened.newer_model = None;
        self.newer_model = Some(Arc::new(NewerModel { opened: Some(Arc::new(opened)), ..model.clone() }));
    }

    /// Whether the newer version's model this design carries still shows what the design builds: no
    /// step, parameter or placement was changed since it was opened. An edit that was undone counts
    /// as none.
    pub fn newer_model_stands(&self) -> bool {
        let opened = self.newer_model.as_ref().and_then(|model| model.opened.as_ref());
        opened.is_some_and(|opened| crate::eval::same_built_shapes(self, opened))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carrying(doc: &Document) -> Document {
        let mut doc = doc.clone();
        let opened = doc.clone();
        doc.keep_newer_model(&NewerModel::new("9.0.0".into(), "later".into(), None, b"m".into(), b"p".into()), opened);
        doc
    }

    #[test]
    fn a_newer_model_stands_until_what_the_design_builds_is_changed() {
        let mut doc = Document::new("plate");
        doc.params.push(crate::Param { name: "a".into(), expr: "10".into(), unit: "mm".into(), comment: String::new(), model: false });
        let doc = carrying(&doc);
        assert!(doc.newer_model_stands());
        assert!(!Document::new("plate").newer_model_stands(), "a design without one");

        let mut renamed = doc.clone();
        renamed.name = "other".into();
        renamed.favorites.insert("solid.box".into());
        assert!(renamed.newer_model_stands(), "neither builds anything");

        let mut edited = doc.clone();
        edited.params[0].expr = "11".into();
        assert!(!edited.newer_model_stands());
        edited.params[0].expr = "10".into();
        assert!(edited.newer_model_stands(), "changed back");
    }
}
