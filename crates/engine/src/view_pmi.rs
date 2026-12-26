//! Which PMI the view shows, and the part of it a named view keeps (#36554).
//!
//! Four eyes decide whether a datum, a frame or a dimension on an annotation plane shows: its
//! plane's, and in the Browser those of its component's Annotations folder, of its kind there and
//! of the item itself. A named view only keeps references, so restoring one sets these eyes, as a
//! person would with `browser.visibility` and `annotation.plane.edit`: saved with the design and undone
//! in one step.

use std::collections::{BTreeSet, HashSet};

use serde_json::Value;
use solidcraft_doc::annotations::PmiRef;

use crate::Session;

/// The Browser key of one kind of PMI in component `component`'s Annotations folder.
fn kind_key(component: u64, item: &PmiRef) -> String {
    let kind = match item {
        PmiRef::Datum { .. } => "datums",
        PmiRef::Frame { .. } => "frames",
        PmiRef::Dimension { .. } => "dimensions",
    };
    format!("c{component}/annotations/{kind}")
}

/// The Browser key of `item`, on an annotation plane of component `component`: what its own eye
/// hides (`Visibility::hidden_folders`).
pub fn item_key(component: u64, item: &PmiRef) -> String {
    let kind = kind_key(component, item);
    match item {
        PmiRef::Datum { id } | PmiRef::Frame { id } => format!("{kind}/{id}"),
        PmiRef::Dimension { plane, id } => format!("{kind}/{plane}/{id}"),
    }
}

/// Whether `key`, inside a component's Annotations folder, is one item's of kind `kind`, as [`item_key`]
/// writes them.
pub(crate) fn is_item_key(kind: &str, key: &str) -> bool {
    match kind {
        "datums" | "frames" => key.parse::<u64>().is_ok(),
        "dimensions" => {
            key.split_once('/').is_some_and(|(plane, id)| plane.parse::<u64>().is_ok() && !id.is_empty() && !id.chars().any(char::is_control))
        }
        _ => false,
    }
}

/// The keys of all PMI of one kind, given the kind's own key (`c0/annotations/datums`). None when `key`
/// is not a kind of PMI's.
pub(crate) fn keys_of_kind(s: &Session, key: &str) -> Option<Vec<String>> {
    let (component, kind) = key.strip_prefix('c')?.split_once("/annotations/")?;
    let component = component.parse::<u64>().ok().filter(|_| matches!(kind, "datums" | "frames" | "dimensions"))?;
    let items = s.doc.annotations.planes.iter().filter(|p| p.component == component).flat_map(|p| p.pmi());
    Some(items.filter(|item| kind_key(component, item) == key).map(|item| item_key(component, &item)).collect())
}

impl Session {
    /// Whether the Browser's eyes show `item`, on an annotation plane of component `component`:
    /// the Annotations folder's, its kind's and its own. The plane has an eye of its own.
    pub fn pmi_item_shown(&self, component: u64, item: &PmiRef) -> bool {
        self.visibility.hidden_folders.is_empty()
            || !(self.folder_hidden(&format!("c{component}/annotations"))
                || self.folder_hidden(&kind_key(component, item))
                || self.folder_hidden(&item_key(component, item)))
    }
}

/// The PMI `view.save` is asked to keep.
#[derive(Clone, Debug, PartialEq)]
pub enum KeptPmi {
    /// None: the view is a camera only.
    CameraOnly,
    /// What shows now.
    Shown,
    /// These items.
    Items(Vec<PmiRef>),
}

/// The most items a call may list.
pub(crate) const MAX_ITEMS: usize = 10_000;

/// `view.save`'s `pmi`, as the handler and its contract type read it.
pub(crate) fn kept_pmi_form(value: &Value) -> Result<KeptPmi, String> {
    match value {
        Value::Null => Ok(KeptPmi::CameraOnly),
        Value::String(word) if word == "shown" => Ok(KeptPmi::Shown),
        Value::Array(items) if items.len() <= MAX_ITEMS => items
            .iter()
            .map(|item| serde_json::from_value(item.clone()).map_err(|e| format!("bad `pmi` item: {e}")))
            .collect::<Result<_, _>>()
            .map(KeptPmi::Items),
        _ => Err(format!("`pmi` must be \"shown\", a list of at most {MAX_ITEMS} items such as {{\"kind\": \"datum\", \"id\": 5}}, or null")),
    }
}

/// The references a view keeps for `asked`: each item once, or the first one the design does not
/// have.
pub(crate) fn keep(s: &Session, asked: KeptPmi) -> Result<Option<Vec<PmiRef>>, String> {
    let planes = &s.doc.annotations.planes;
    match asked {
        KeptPmi::CameraOnly => Ok(None),
        KeptPmi::Shown => {
            Ok(Some(planes.iter().filter(|p| !p.hidden).flat_map(|p| p.pmi().filter(|item| s.pmi_item_shown(p.component, item))).collect()))
        }
        KeptPmi::Items(items) => {
            let there: HashSet<PmiRef> = planes.iter().flat_map(|p| p.pmi()).collect();
            let mut seen = HashSet::new();
            let items: Vec<PmiRef> = items.into_iter().filter(|item| seen.insert(item.clone())).collect();
            match items.iter().find(|item| !there.contains(item)) {
                Some(PmiRef::Datum { id }) => Err(format!("`pmi`: the design has no datum {id}")),
                Some(PmiRef::Frame { id }) => Err(format!("`pmi`: the design has no feature control frame {id}")),
                Some(PmiRef::Dimension { plane, id }) => Err(format!("`pmi`: annotation plane {plane} has no dimension `{id}`")),
                None => Ok(Some(items)),
            }
        }
    }
}

/// Shows the design's PMI that is in `kept` and hides the rest; the items of `kept` the design no
/// longer has are returned.
///
/// The rest is hidden one by one and never with its plane, so showing its kind with
/// `browser.visibility {contents: true}` always brings it back. A folder or plane that hides a kept
/// item is opened. Notes and weld symbols are not PMI: those it hid stay hidden by eyes of their own.
pub(crate) fn restore(s: &mut Session, kept: &[PmiRef]) -> Vec<PmiRef> {
    let wanted: HashSet<&PmiRef> = kept.iter().collect();
    let mut missing = wanted.clone();
    let (mut shown, mut hidden) = (HashSet::new(), Vec::new());
    let (mut planes, mut opened) = (HashSet::new(), BTreeSet::new());
    for plane in &s.doc.annotations.planes {
        let (keep, rest): (Vec<PmiRef>, Vec<PmiRef>) = plane.pmi().partition(|item| wanted.contains(item));
        if plane.hidden {
            // One with nothing to show stays as it is.
            if keep.is_empty() {
                continue;
            }
            planes.insert(plane.id);
        }
        for item in &keep {
            missing.remove(item);
            shown.insert(kind_key(plane.component, item));
            shown.insert(item_key(plane.component, item));
        }
        let folder = format!("c{}/annotations", plane.component);
        if !keep.is_empty() && s.folder_hidden(&folder) {
            opened.insert(plane.component);
            shown.insert(folder);
        }
        hidden.extend(rest.iter().map(|item| item_key(plane.component, item)));
    }
    let missing: Vec<PmiRef> = kept.iter().filter(|item| missing.contains(item)).cloned().collect();
    for component in opened {
        if s.doc.notes.iter().any(|n| n.component == component) {
            hidden.push(format!("c{component}/annotations/notes"));
        }
        // Weld symbols are in the design's own folder.
        if component == 0 && !s.doc.welds.is_empty() {
            hidden.push("c0/annotations/welds".into());
        }
    }
    if !planes.is_empty() {
        let doc = s.doc_mut();
        for plane in doc.annotations.planes.iter_mut().filter(|p| planes.contains(&p.id)) {
            plane.hidden = false;
        }
        for note in doc.notes.iter_mut().filter(|n| n.plane.is_some_and(|id| planes.contains(&id))) {
            note.hidden = true;
        }
    }
    let folders = &mut s.visibility.hidden_folders;
    folders.retain(|key| !shown.contains(key));
    let already: HashSet<String> = folders.iter().cloned().collect();
    folders.extend(hidden.into_iter().filter(|key| !already.contains(key)));
    // `view.apply` has no undo step for a camera. This is a change of the design, so it gets one
    // when something did change.
    crate::frames::note_inner_undoable();
    missing
}
