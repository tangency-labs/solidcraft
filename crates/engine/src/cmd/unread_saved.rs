//! What an open says of a body whose saved shape this version cannot read: the design shows what
//! its timeline rebuilds, which may differ, and the saved shape stays in the file
//! ([`solidcraft_doc::unread_body`]).

use std::sync::Arc;

use solidcraft_doc::unread_body::UnreadBody;

use crate::Session;

/// One line for each of `unread`, the bodies of the design just opened in `s` whose saved shape
/// could not be read.
pub(super) fn notices(s: &Session, unread: &[UnreadBody]) -> Vec<String> {
    let state = s.model.state();
    let mut said: Vec<String> = Vec::new();
    for body in unread {
        let name = &body.name;
        let failing = failing(s, body);
        let line = if !failing.is_empty() {
            format!(
                "{name}: its shape was saved, but this version of SolidCraft could not read it, and rebuilding it failed at {}. The file still holds the saved shape, and saving the design keeps it there",
                failing.join(", ")
            )
        } else if state.body(name).is_none() {
            format!(
                "{name}: its shape was saved, but this version of SolidCraft could not read it, and the design no longer builds this body. The file still holds the saved shape, and saving the design keeps it there"
            )
        } else {
            format!("{name}: its saved shape could not be read, so what is shown is rebuilt and may differ from it")
        };
        if !said.contains(&line) {
            said.push(line);
        }
    }
    said
}

/// The names of the features that fail on `body`: those that made and changed it when it was
/// saved, and those that name it.
fn failing(s: &Session, body: &UnreadBody) -> Vec<String> {
    let fails = |id: u64| s.model.result(id).is_some_and(|r| !r.skipped && r.error.is_some());
    s.doc
        .features
        .iter()
        .filter(|f| fails(f.id) && (body.features.contains(&f.id) || f.kind.input_bodies().contains(&body.name)))
        .map(|f| f.name.clone())
        .collect()
}

impl Session {
    /// Have the design just opened carry `unread` ([`solidcraft_doc::Document::unread_bodies`]).
    /// Nothing it is changes, so it stays as saved.
    pub(super) fn keep_unread_bodies(&mut self, unread: &[UnreadBody]) {
        if unread.is_empty() {
            return;
        }
        let as_saved = Arc::ptr_eq(&self.doc, &self.saved);
        let mut doc = (*self.doc).clone();
        solidcraft_doc::unread_body::add(&mut doc.unread_bodies, unread);
        self.set_doc(doc);
        if as_saved {
            self.saved = self.doc.clone();
            self.forget_dirty_answer();
        }
    }
}

/// What the open says, once for the design just opened in `s`, when a newer version saved its shapes
/// in a form this one can't read ([`solidcraft_doc::newer_model`]). The design's names are settled
/// first, so that settling them later is no change of it.
pub(super) fn newer_model_opened(s: &mut Session) -> Option<String> {
    let model = s.doc.newer_model.clone()?;
    let as_saved = Arc::ptr_eq(&s.doc, &s.saved) || !s.document_differs();
    s.pin_body_names();
    s.pin_dropped_link_names();
    s.settle_cap_names();
    let opened = s.design().into_owned();
    s.doc_mut().keep_newer_model(&model, opened);
    if as_saved {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    let failed: Vec<&str> =
        s.model.results.iter().filter(|r| !r.skipped && r.error.is_some()).filter_map(|r| s.doc.feature(r.id)).map(|f| f.name.as_str()).collect();
    let by = if model.app.is_empty() { String::new() } else { format!(" ({})", model.app) };
    let failed = match failed.as_slice() {
        [] => String::new(),
        [one] => format!(" {one} could not be rebuilt."),
        many => {
            let shown = many.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
            let more = if many.len() > NAMED { format!(" and {} more", many.len() - NAMED) } else { String::new() };
            format!(" These could not be rebuilt: {shown}{more}.")
        }
    };
    Some(format!(
        "This design was saved by a newer version of SolidCraft{by}, and this version can't read the shapes saved with it. What you see is rebuilt from its steps and may look different.{failed} Saving keeps the saved shapes in the file as long as you don't change the design's steps, parameters or placements"
    ))
}

/// The most failed steps the open names.
const NAMED: usize = 10;

/// What a save of `s` that left the newer version's shapes out says, `path` being the design's
/// own file when the save replaced it, whose previous version is beside it. Said once: the design
/// no longer carries them, but undoing the change brings them back.
pub(super) fn newer_model_not_kept(s: &mut Session, path: Option<&str>) -> Option<String> {
    s.doc.newer_model.as_ref()?;
    s.doc_mut().newer_model = None;
    let previous = path.map(|path| format!("{path}.bak")).filter(|backup| solidcraft_io::vfs::len(backup).is_ok());
    let previous = previous.map(|backup| format!(" The previous file, `{backup}`, still has them.")).unwrap_or_default();
    Some(format!(
        "The shapes a newer version of SolidCraft saved with this design are not in the file any more, because they don't fit the design as it is now.{previous}"
    ))
}
