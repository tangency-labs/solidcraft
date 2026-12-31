//! Which PMI the view shows, and the part of it a named view keeps (#36554).
//!
//! Four eyes decide whether a datum, a frame or a dimension on an annotation plane shows: its
//! plane's, and in the Browser those of its component's Annotations folder, of its kind there and
//! of the item itself. A named view only keeps references, so restoring one sets these eyes, as a
//! person would with `browser.visibility` and `annotation.plane.edit`: saved with the design and undone
//! in one step.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationPlane, PmiRef};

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
    /// The named view restored last with its PMI, until another one is. It is a matter of this session
    /// and not saved with the design; turning the model does not end it.
    pub fn shown_view(&self) -> Option<&solidcraft_doc::NamedView> {
        let name = self.shown_view.as_ref()?;
        self.doc.named_views.iter().find(|v| v.name == *name)
    }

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

/// What `view.pmi.add` and `view.pmi.remove` take in `items`: one item, or several by what they have in
/// common.
#[derive(Clone, Debug, PartialEq)]
pub enum PmiPick {
    Item(PmiRef),
    /// Everything on an annotation plane.
    Plane(u64),
    /// Every item of a kind: `datum`, `frame` or `dimension`.
    Kind(&'static str),
}

const KINDS: [&str; 3] = ["datum", "frame", "dimension"];

impl PmiPick {
    /// Reads `{kind: "datum", id: 5}`, `{plane: 3}` or `{kind: "datum"}`.
    pub(crate) fn read(value: Value) -> Result<PmiPick, String> {
        let alone = value.as_object().filter(|o| o.len() == 1);
        if let Some(plane) = alone.and_then(|o| o.get("plane")).and_then(Value::as_u64) {
            return Ok(PmiPick::Plane(plane));
        }
        if let Some(kind) = alone.and_then(|o| o.get("kind")).and_then(Value::as_str)
            && let Some(kind) = KINDS.into_iter().find(|k| *k == kind)
        {
            return Ok(PmiPick::Kind(kind));
        }
        serde_json::from_value(value)
            .map(PmiPick::Item)
            .map_err(|e| format!("must be a PMI item such as {{\"kind\": \"datum\", \"id\": 5}}, {{\"plane\": 3}} or {{\"kind\": \"datum\"}} ({e})"))
    }

    /// Whether it takes `item`, which is on annotation plane `on` (None: the design no longer has it).
    fn takes(&self, on: Option<u64>, item: &PmiRef) -> bool {
        match self {
            PmiPick::Item(one) => one == item,
            PmiPick::Plane(id) => on == Some(*id) || matches!(item, PmiRef::Dimension { plane, .. } if plane == id),
            PmiPick::Kind(kind) => {
                *kind
                    == match item {
                        PmiRef::Datum { .. } => "datum",
                        PmiRef::Frame { .. } => "frame",
                        PmiRef::Dimension { .. } => "dimension",
                    }
            }
        }
    }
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
                Some(item) => Err(format!("`pmi`: {}", not_there(item))),
                None => Ok(Some(items)),
            }
        }
    }
}

/// Why an item the design does not have is refused.
fn not_there(item: &PmiRef) -> String {
    match item {
        PmiRef::Datum { id } => format!("the design has no datum {id}"),
        PmiRef::Frame { id } => format!("the design has no feature control frame {id}"),
        PmiRef::Dimension { plane, id } => format!("annotation plane {plane} has no dimension `{id}`"),
    }
}

/// The places of the named views called `names` in the design, each once; or the first name no view has.
pub(crate) fn named(s: &Session, names: &[String]) -> Result<Vec<usize>, String> {
    let mut found = Vec::new();
    for name in names {
        let i = s.doc.named_views.iter().position(|v| v.name == *name).ok_or_else(|| format!("no named view `{name}`"))?;
        if !found.contains(&i) {
            found.push(i);
        }
    }
    Ok(found)
}

/// The design's items that `picks` take, each once, in the order of the planes; or why one takes none.
fn picked(s: &Session, picks: &[PmiPick]) -> Result<Vec<PmiRef>, String> {
    let planes = &s.doc.annotations.planes;
    let there: Vec<(u64, PmiRef)> = planes.iter().flat_map(|p| p.pmi().map(|item| (p.id, item))).collect();
    for pick in picks {
        if there.iter().any(|(on, item)| pick.takes(Some(*on), item)) {
            continue;
        }
        return Err(match pick {
            PmiPick::Item(item) => not_there(item),
            PmiPick::Plane(id) if s.doc.annotations.plane(*id).is_none() => format!("no annotation plane {id}"),
            PmiPick::Plane(id) => format!("annotation plane {id} has no PMI"),
            PmiPick::Kind(kind) => format!("the design has no {kind}"),
        });
    }
    Ok(there.into_iter().filter(|(on, item)| picks.iter().any(|pick| pick.takes(Some(*on), item))).map(|(_, item)| item).collect())
}

/// Adds the items `picks` take to the views called `names`, and says how many entries that makes. A
/// view that kept its camera only shows these items, and only them, from now on. The view that shows
/// now shows them at once.
pub(crate) fn add(s: &mut Session, names: &[String], picks: &[PmiPick]) -> Result<usize, String> {
    let views = named(s, names)?;
    let items = picked(s, picks)?;
    let mut added = 0;
    for i in &views {
        let Some(view) = s.doc.named_views.get(*i) else { continue };
        let kept: HashSet<&PmiRef> = view.pmi.iter().flatten().collect();
        let new: Vec<PmiRef> = items.iter().filter(|item| !kept.contains(item)).cloned().collect();
        if new.is_empty() {
            continue;
        }
        added += new.len();
        let first = view.pmi.is_none();
        let shows = s.shown_view().is_some_and(|v| v.name == view.name);
        if let Some(view) = s.doc_mut().named_views.get_mut(*i) {
            view.pmi.get_or_insert_default().extend(new.iter().cloned());
        }
        if shows {
            // What a person hid or showed by hand since stays so.
            let mut now = if first { Vec::new() } else { keep(s, KeptPmi::Shown)?.unwrap_or_default() };
            now.extend(new);
            restore(s, &now);
        }
    }
    Ok(added)
}

/// Takes the items `picks` take out of the views called `names`, and says how many entries went. The
/// items stay in the design. The view that shows now hides them at once.
pub(crate) fn remove(s: &mut Session, names: &[String], picks: &[PmiPick]) -> Result<usize, String> {
    let views = named(s, names)?;
    let on: HashMap<PmiRef, &AnnotationPlane> = s.doc.annotations.planes.iter().flat_map(|p| p.pmi().map(move |item| (item, p))).collect();
    let mut removed = 0;
    let (mut left, mut hidden) = (Vec::new(), Vec::new());
    for i in views {
        let Some(view) = s.doc.named_views.get(i) else { continue };
        let Some(kept) = &view.pmi else {
            return Err(format!("view `{}` keeps its camera only and has no PMI to take out", view.name));
        };
        let (gone, stay): (Vec<PmiRef>, Vec<PmiRef>) =
            kept.iter().cloned().partition(|item| picks.iter().any(|pick| pick.takes(on.get(item).map(|p| p.id), item)));
        if gone.is_empty() {
            continue;
        }
        removed += gone.len();
        if s.shown_view().is_some_and(|v| v.name == view.name) {
            hidden.extend(gone.iter().filter_map(|item| on.get(item).map(|p| item_key(p.component, item))));
        }
        left.push((i, stay));
    }
    if left.is_empty() {
        return Ok(0);
    }
    let doc = s.doc_mut();
    for (i, stay) in left {
        if let Some(view) = doc.named_views.get_mut(i) {
            view.pmi = Some(stay);
        }
    }
    let folders = &mut s.visibility.hidden_folders;
    hidden.retain(|key| !folders.contains(key));
    folders.extend(hidden);
    Ok(removed)
}

/// After Undo or Redo took the design from the named views `before` to those it has now: a view renamed
/// by the step is still the one that shows ([`Session::shown_view`]). One the step brought back is found
/// by its name, which is kept when it is deleted.
pub(crate) fn follow_rename(s: &mut Session, before: &[solidcraft_doc::NamedView]) {
    let now = &s.doc.named_views;
    let Some(shown) = s.shown_view.as_deref().filter(|name| now.iter().all(|v| v.name != *name)) else { return };
    let renamed = before
        .iter()
        .zip(now)
        .find(|(was, _)| was.name == shown)
        .map(|(was, is)| (solidcraft_doc::NamedView { name: is.name.clone(), ..was.clone() }, is));
    if before.len() == now.len()
        && let Some((was, is)) = renamed
        && was == *is
    {
        s.shown_view = Some(is.name.clone());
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
