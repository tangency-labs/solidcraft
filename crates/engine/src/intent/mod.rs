//! Manufacturing intent (#21070, RFC 0023): things the design says about how it is made that
//! the model does not hold. The design keeps the fabrication mode, each mode's settings and the
//! user's choices ([`solidcraft_doc::ManufacturingIntent`]); this module holds what finds and
//! applies them. Nothing here ever enters the timeline or changes a B-rep:
//!
//! - **detect**: each kind searches the exact model for the things its rules find;
//! - **overlay**: the same things as shapes the host draws over the model;
//! - **apply on a copy**: an export hands the kinds its own copy of the bodies, and they add to
//!   it what the active mode's intent says.
//!
//! # Kinds
//!
//! A kind is one type that implements [`IntentKind`], in its own module, plus one line in
//! [`REGISTRY`]. A kind is known by its string id (the name saved in the design), looked up by
//! id ([`kind`]); its per-item values are typed, serializable data ([`IntentValue`]) that the
//! design keeps and the kind reads; nothing in the core matches on a closed set of kinds. That
//! is the shape a plugin could register kinds into later; there is no plugin API now. The commands (`intent.*`), the overlay, the export hook and the saved format
//! are all generic and need no change for a new kind. [`print_bridge`] is the first.
//!
//! # Items and states
//!
//! A kind's search returns [`Suggestion`]s. Each is matched to the design's saved item for the
//! same kind, body and first face (an [`Entry`]); the item's state is `auto` (applies as
//! found), `on` or `off`. A saved item whose thing the search no longer finds stays in the
//! report with `detected: false` and applies nowhere: nothing is guessed.

use std::any::Any;
use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_doc::{Document, FabricationMode, IntentState, IntentValue, ModelBody, ModelState};
use solidcraft_io::Format;

pub mod print_bridge;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// What a kind sees while it searches or draws: the design, its evaluated bodies, and the mode
/// the intent is read for.
pub struct Ctx<'a> {
    pub doc: &'a Document,
    pub state: &'a ModelState,
    pub mode: FabricationMode,
}

/// One thing a kind's search found.
#[derive(Clone, Debug)]
pub struct Suggestion {
    /// The body as the model shows it.
    pub instance: String,
    /// The body's definition name, which a saved item is held under.
    pub body: String,
    /// The faces by persistent name; the first is the one the saved item is held by.
    pub target: Vec<String>,
    /// The same faces by index in the body, so a pick on any of them finds this thing.
    pub faces: Vec<usize>,
    /// What the kind calls this one (`step`, `roof`).
    pub variant: String,
    /// Where it is, in mm.
    pub at: Option<[f64; 3]>,
    /// A size worth reporting, in mm.
    pub radius_mm: Option<f64>,
    /// What the kind needs again when it draws or applies this one. Only the kind reads it.
    pub data: Arc<dyn Any + Send + Sync>,
}

/// A thing the report lists: a search result with the user's choice, or a saved choice whose
/// thing is no longer found.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The kind's id.
    pub kind: String,
    /// The body as the model shows it (the definition name when the thing is not found).
    pub instance: String,
    /// The body's definition name.
    pub body: String,
    /// The faces by persistent name; the first is what the saved item is held by.
    pub target: Vec<String>,
    /// The user's choice (`auto` when none is saved).
    pub state: IntentState,
    /// The item's eye: the view draws it (apart from `state`).
    pub visible: bool,
    /// The kind's search finds it now.
    pub detected: bool,
    /// It applies in an export and shows as applying: found, and not switched off.
    pub active: bool,
    /// What the search found; `None` when it is not found.
    pub suggestion: Option<Suggestion>,
}

impl Entry {
    /// The kind's own name for this one, if found.
    pub fn variant(&self) -> Option<&str> {
        self.suggestion.as_ref().map(|s| s.variant.as_str())
    }

    /// The kind's data for this one, if found and of type `T`.
    pub fn data<T: Any>(&self) -> Option<&T> {
        self.suggestion.as_ref().and_then(|s| s.data.downcast_ref::<T>())
    }
}

/// A shape the host draws over the model for one entry, in design coordinates (mm).
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayShape {
    /// Exact solids, drawn translucent: the view tessellates them as it does any model body.
    Solid(Solids),
    /// A line through points, closed back to the first when `closed`.
    Polyline { points: Vec<[f64; 3]>, closed: bool },
    /// A short text at a point.
    Label { at: [f64; 3], text: String },
}

/// The solids of an overlay shape, handed to the view as model bodies (exact B-reps).
#[derive(Clone, Debug)]
pub struct Solids(pub Vec<std::sync::Arc<solidcraft_doc::ModelBody>>);

impl PartialEq for Solids {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
    }
}

/// What one entry draws.
#[derive(Clone, Debug)]
pub struct Overlay {
    pub kind: String,
    /// It applies in an export (drawn in the preview colour); else it is switched off (dim).
    pub active: bool,
    pub shapes: Vec<OverlayShape>,
}

/// What the overlay shows now, and how many things the searches found.
#[derive(Clone, Debug, Default)]
pub struct Overlays {
    pub items: Vec<Overlay>,
    pub found: usize,
    pub active: usize,
}

/// What an export added to its own copy of the model, and what it left out.
#[derive(Debug, Default)]
pub struct Added {
    /// The bodies the copy now also holds.
    pub names: Vec<String>,
    /// Each added body with the body it belongs to, so a later step that moves bodies (laying
    /// them on their print faces) moves them together.
    pub hosts: Vec<(String, String)>,
    /// What was left out and why.
    pub warnings: Vec<String>,
}

/// The export's own copy of the model, which kinds add to. The design is not touched.
pub struct ExportCopy<'a> {
    pub state: &'a mut ModelState,
    pub added: Added,
}

impl ExportCopy<'_> {
    /// Add a body to the copy, named `<base> <n>` (the next number for that base), belonging to
    /// the body shown as `host`.
    pub fn add_body(&mut self, host: &str, base: &str, body: solidcraft_kernel::Body) {
        let n = self.added.names.iter().filter(|x| x.starts_with(base)).count() + 1;
        let name = format!("{base} {n}");
        let feature = self.state.bodies.iter().find(|b| b.name == host).map_or(0, |b| b.feature);
        self.state.bodies.push(ModelBody::new(name.clone(), body, feature));
        self.added.hosts.push((name.clone(), host.to_string()));
        self.added.names.push(name);
    }

    /// Say what was left out.
    pub fn warn(&mut self, text: String) {
        self.added.warnings.push(text);
    }
}

/// One kind of manufacturing intent.
pub trait IntentKind: Sync {
    /// The kind's name in the design file and the commands (`print_bridge`).
    fn id(&self) -> &'static str;

    /// The modes this kind has something to say in. In any other mode it neither shows nor
    /// applies.
    fn modes(&self) -> &'static [FabricationMode];

    /// The modes in which an item of this kind can carry a value of its own (`intent.set`'s
    /// `value`). Default none.
    fn value_modes(&self) -> &'static [FabricationMode] {
        &[]
    }

    /// Check a value an item is about to keep for `mode` (`intent.set`'s `value`), in the kind's
    /// own words. Default: any value of a mode in [`IntentKind::value_modes`] is fine.
    fn check_value(&self, _mode: FabricationMode, _value: &IntentValue) -> Result<(), String> {
        Ok(())
    }

    /// The face names that hold a thing at a picked point where no rule found one (for print
    /// bridges, the two faces of a picked circular edge), when the kind lets a person say `on`
    /// there. Default none: the kind takes only what its search finds.
    fn pick_edge(&self, _cx: &Ctx, _body: &ModelBody, _point: [f64; 3]) -> Option<Vec<String>> {
        None
    }

    /// Build again the thing a saved `on` item holds by `faces` on `body`, where the search no
    /// longer finds it (a picked circle). Default none.
    fn restore(&self, _cx: &Ctx, _body: &ModelBody, _faces: &[String]) -> Option<Suggestion> {
        None
    }

    /// Search the exact model for the things this kind's rules find in `cx.mode`.
    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String>;

    /// What to draw for a found entry that is this kind's.
    fn overlay(&self, cx: &Ctx, entry: &Entry) -> Vec<OverlayShape>;

    /// Add what the active entries say to the export's copy. `entries` are this kind's, found
    /// and not switched off, on the bodies being exported. A kind that has nothing to say in
    /// `format` adds nothing.
    fn apply_on_copy(&self, doc: &Document, mode: FabricationMode, entries: &[&Entry], format: Format, copy: &mut ExportCopy);
}

/// Every kind there is. Adding a kind: one module and one line here.
pub static REGISTRY: &[&dyn IntentKind] = &[&print_bridge::PrintBridge];

#[cfg(test)]
thread_local! {
    static EXTRA: std::cell::RefCell<Vec<&'static dyn IntentKind>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Register a kind for the rest of this test's thread.
#[cfg(test)]
pub(crate) fn register_for_test(kind: &'static dyn IntentKind) {
    EXTRA.with(|e| e.borrow_mut().push(kind));
}

/// The kinds, in order.
pub fn kinds() -> Vec<&'static dyn IntentKind> {
    #[allow(unused_mut)]
    let mut all: Vec<&'static dyn IntentKind> = REGISTRY.to_vec();
    #[cfg(test)]
    EXTRA.with(|e| all.extend(e.borrow().iter().copied()));
    all
}

/// The kind with this id.
pub fn kind(id: &str) -> Option<&'static dyn IntentKind> {
    kinds().into_iter().find(|k| k.id() == id)
}

/// Every thing the kinds find in `mode`, with the user's choice for each, then the saved items
/// whose thing is not found now. `only` limits it to one kind. Changes nothing. In mode none no
/// kind has anything to say.
pub fn report(doc: &Document, state: &ModelState, mode: FabricationMode, only: Option<&str>) -> Result<Vec<Entry>, String> {
    let mut out: Vec<Entry> = Vec::new();
    let intent = &doc.manufacturing_intent;
    let cx = Ctx { doc, state, mode };
    for k in kinds() {
        if only.is_some_and(|o| o != k.id()) || !k.modes().contains(&mode) {
            continue;
        }
        let mut matched: BTreeSet<(String, String)> = BTreeSet::new();
        for s in k.detect(&cx)? {
            let first = s.target.first().cloned().unwrap_or_default();
            let saved = intent.item(k.id(), &s.body, &first);
            let choice = saved.map_or(IntentState::Auto, |x| x.state);
            let visible = saved.is_none_or(|x| x.visible);
            matched.insert((s.body.clone(), first));
            out.push(Entry {
                kind: k.id().to_string(),
                instance: s.instance.clone(),
                body: s.body.clone(),
                target: s.target.clone(),
                state: choice,
                visible,
                detected: true,
                active: choice != IntentState::Off,
                suggestion: Some(s),
            });
            if out.len() >= solidcraft_doc::manufacturing_intent::MAX_ITEMS {
                return Ok(out);
            }
        }
        for x in intent.items.iter().filter(|x| x.kind == k.id()) {
            let first = x.target.faces.first().cloned().unwrap_or_default();
            if !matched.contains(&(x.target.body.clone(), first)) {
                // An `on` the search does not find stands on what was picked (a kind that can
                // build it again does); anything else is only listed.
                let restored = (x.state == IntentState::On)
                    .then(|| cx.state.bodies.iter().find(|b| b.definition_name() == x.target.body).and_then(|b| k.restore(&cx, b, &x.target.faces)))
                    .flatten();
                out.push(Entry {
                    kind: x.kind.clone(),
                    instance: restored.as_ref().map_or_else(|| x.target.body.clone(), |r| r.instance.clone()),
                    body: x.target.body.clone(),
                    target: x.target.faces.clone(),
                    state: x.state,
                    visible: x.visible,
                    detected: false,
                    active: restored.is_some(),
                    suggestion: restored,
                });
            }
        }
    }
    Ok(out)
}

/// What the view draws for the design's mode: one entry's shapes for each thing found.
pub fn overlays(doc: &Document, state: &ModelState, mode: FabricationMode) -> Result<Overlays, String> {
    Ok(overlays_of(doc, state, mode, &report(doc, state, mode, None)?))
}

/// [`overlays`] for a report already made (`entries` as [`report`] returned them for the same
/// design, state and mode).
pub fn overlays_of(doc: &Document, state: &ModelState, mode: FabricationMode, entries: &[Entry]) -> Overlays {
    let cx = Ctx { doc, state, mode };
    let mut out = Overlays::default();
    for e in entries.iter().filter(|e| e.suggestion.is_some()) {
        if e.detected {
            out.found += 1;
        }
        if e.active {
            out.active += 1;
        }
        if !e.visible {
            continue;
        }
        let Some(k) = kind(&e.kind) else { continue };
        let shapes = k.overlay(&cx, e);
        if !shapes.is_empty() {
            out.items.push(Overlay { kind: e.kind.clone(), active: e.active, shapes });
        }
    }
    out
}

/// Whether the design's intent has anything to apply in an export now: its mode is not none and
/// some thing is found and not switched off.
pub fn has_active(doc: &Document, state: &ModelState) -> bool {
    let mode = doc.fabrication_mode();
    !mode.is_none() && report(doc, state, mode, None).is_ok_and(|found| found.iter().any(|e| e.active))
}

/// The one export hook: apply the design's active mode's intent to `state`, the export's own
/// copy of the model. `want` is the export's `apply_intent` option: `Some(false)` applies
/// nothing; `Some(true)` and `None` (the default) apply the intent of the design's mode, so a
/// design whose mode is none exports exactly as it always did. `bodies` is the export's body
/// list (empty: all); the bodies added for listed bodies are for the caller to add to its list
/// ([`Added::names`]). The design is not touched.
pub fn apply_on_copy(doc: &Document, state: &mut ModelState, bodies: &[String], format: Format, want: Option<bool>) -> Result<Added, String> {
    let mode = doc.fabrication_mode();
    if want == Some(false) || mode.is_none() {
        return Ok(Added::default());
    }
    let entries = report(doc, state, mode, None)?;
    let mut copy = ExportCopy { state, added: Added::default() };
    for k in kinds() {
        let mine: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.kind == k.id() && e.active && e.suggestion.is_some() && (bodies.is_empty() || bodies.contains(&e.instance)))
            .collect();
        if !mine.is_empty() {
            k.apply_on_copy(doc, mode, &mine, format, &mut copy);
        }
    }
    Ok(copy.added)
}
