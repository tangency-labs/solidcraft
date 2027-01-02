//! Welds hidden with their parts in the 3D view (#46200): a weld whose parts are all hidden, by their eyes, a folder
//! or an Isolate, is not drawn, neither its bead nor its symbol. One that still has a part on show stays.
//!
//! Display only: a weld's own eye, exports and drawings are as ever.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Weak};

use solidcraft_engine::Session;
use solidcraft_engine::doc::weld::{WeldPick, WeldRecord};
use solidcraft_engine::doc::{Document, ModelState};

/// What the hidden welds were worked out from: the design, its model, and what is hidden in it.
#[derive(Clone)]
struct Of {
    doc: Weak<Document>,
    model: Weak<ModelState>,
    bodies: Vec<String>,
    occurrences: Vec<Vec<u64>>,
    folders: Vec<String>,
    sketch: Option<u64>,
}

impl Of {
    fn is(&self, s: &Session, model: &Arc<ModelState>) -> bool {
        let v = &s.visibility;
        std::ptr::eq(self.doc.as_ptr(), Arc::as_ptr(&s.doc))
            && std::ptr::eq(self.model.as_ptr(), Arc::as_ptr(model))
            && self.bodies == v.hidden_bodies
            && self.occurrences == v.hidden_occurrences
            && self.folders == v.hidden_folders
            && self.sketch == s.active_sketch
    }
}

thread_local! {
    /// The view asks several times a frame.
    static WELDS: RefCell<Option<(Of, Arc<BTreeSet<u64>>)>> = const { RefCell::new(None) };
    /// The last world with beads left out: the one it was, the welds, and what is left of it.
    static LEFT: RefCell<Option<(Weak<ModelState>, Arc<BTreeSet<u64>>, Arc<ModelState>)>> = const { RefCell::new(None) };
}

/// The part a pick is on: a fixed point names no body, but the part it goes with.
fn part_of(pick: &WeldPick) -> Option<&str> {
    pick.body.as_deref().or_else(|| pick.from_edges.as_ref()?.part.as_deref())
}

/// The welds whose parts, all those they were picked on, are hidden. None while the last Isolate was of
/// welds, which shows the beads asked for whatever their parts are.
pub(crate) fn with_their_parts(s: &Session) -> Arc<BTreeSet<u64>> {
    let v = &s.visibility;
    let none_hidden = v.hidden_bodies.is_empty() && v.hidden_occurrences.is_empty() && v.hidden_folders.is_empty() && s.active_sketch.is_none();
    if s.doc.welds.is_empty() || none_hidden || v.before_isolate.as_ref().is_some_and(|before| before.welds_last) {
        return Arc::default();
    }
    let model = s.model.state();
    if let Some(kept) = WELDS.with(|c| c.borrow().as_ref().filter(|(of, _)| of.is(s, &model)).map(|(_, welds)| welds.clone())) {
        return kept;
    }
    let hidden = |weld: &&WeldRecord| {
        let mut parts = weld.settings.picks.values().flatten().filter_map(part_of).peekable();
        // (a weld along a sketch is on no part)
        parts.peek().is_some() && parts.all(|part| !s.body_visible(part))
    };
    let welds: Arc<BTreeSet<u64>> = Arc::new(s.doc.welds.iter().filter(hidden).map(|weld| weld.id).collect());
    let of = Of {
        doc: Arc::downgrade(&s.doc),
        model: Arc::downgrade(&model),
        bodies: v.hidden_bodies.clone(),
        occurrences: v.hidden_occurrences.clone(),
        folders: v.hidden_folders.clone(),
        sketch: s.active_sketch,
    };
    WELDS.with(|c| *c.borrow_mut() = Some((of, welds.clone())));
    welds
}

/// `world`, as the view draws it with the welds' beads, without those of the welds hidden with their parts.
pub(crate) fn left_out(s: &Session, world: Arc<ModelState>) -> Arc<ModelState> {
    let welds = with_their_parts(s);
    if welds.is_empty() {
        // (the last one is let go with the design it was of)
        LEFT.with(|c| c.borrow_mut().take());
        return world;
    }
    let kept =
        |(of, left, _): &&(Weak<ModelState>, Arc<BTreeSet<u64>>, Arc<ModelState>)| std::ptr::eq(of.as_ptr(), Arc::as_ptr(&world)) && *left == welds;
    if let Some(shown) = LEFT.with(|c| c.borrow().as_ref().filter(kept).map(|(.., shown)| shown.clone())) {
        return shown;
    }
    let ids: Vec<u64> = welds.iter().copied().collect();
    let beads: HashSet<String> = s.weld_bead_names(&ids).into_iter().collect();
    if !world.bodies.iter().any(|body| beads.contains(&body.name)) {
        return world;
    }
    let mut shown = (*world).clone();
    shown.bodies.retain(|body| !beads.contains(&body.name));
    let shown = Arc::new(shown);
    LEFT.with(|c| *c.borrow_mut() = Some((Arc::downgrade(&world), welds, shown.clone())));
    shown
}
