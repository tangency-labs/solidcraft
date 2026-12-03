//! Manufacturing intent (#21070, RFC 0023): things the design says about how it is made that
//! the model does not hold. The design keeps its setups (a process, a target and a profile
//! each), the active one and the user's choices ([`solidcraft_doc::ManufacturingIntent`]); this
//! module holds what finds and applies them. Nothing here ever enters the timeline or changes a
//! B-rep:
//!
//! - **detect**: each kind searches the exact model for the things its rules find;
//! - **overlay**: the same things as shapes the host draws over the model;
//! - **apply on a copy**: an export *from a setup* hands the kinds its own copy of the bodies,
//!   and they add to it what that setup's intent says. A plain export applies nothing.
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
//!
//! Every entry also has a [`Status`], one vocabulary for every kind: OK, Lost (a named pick no
//! longer resolves) or No longer fits (it applies but would be invalid or too thin; with the
//! size that does fit when the kind can say). It is computed each time, never saved.

use std::any::Any;
use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_doc::{Document, FabricationMode, FdmSettings, IntentSetup, IntentState, IntentValue, ModelBody, ModelState, SetupTarget};
use solidcraft_io::Format;

pub mod print_bridge;

/// What a kind sees while it searches or draws: the design, its evaluated bodies, and the
/// setup the intent is read for (its process and its profile).
pub struct Ctx<'a> {
    pub doc: &'a Document,
    pub state: &'a ModelState,
    pub mode: FabricationMode,
    pub profile: &'a FdmSettings,
}

impl<'a> Ctx<'a> {
    /// The context of `setup`.
    pub fn of(doc: &'a Document, state: &'a ModelState, setup: &'a IntentSetup) -> Self {
        Self { doc, state, mode: setup.process, profile: &setup.profile }
    }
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

/// How an item stands, one vocabulary for every kind (and as welds have it). Computed from the
/// final model each time the report is made, never saved. It is separate from the user's choice
/// ([`IntentState`]: auto, on or off).
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// The item resolves and its result is valid.
    Ok,
    /// A named pick no longer resolves (its face is gone, or no rule finds its thing). Re-pick to
    /// fix.
    Lost { reason: String },
    /// The item applies, but its result would be invalid or too thin. `fits` is the size in mm
    /// that does fit (a bridge's layer room, the minimum wall's limit) when the kind can say.
    NoLongerFits { reason: String, fits: Option<f64> },
}

impl Status {
    /// The status's name in the commands: `ok`, `lost` or `no_longer_fits`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Lost { .. } => "lost",
            Self::NoLongerFits { .. } => "no_longer_fits",
        }
    }

    /// Why, for `Lost` and `NoLongerFits`.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Ok => None,
            Self::Lost { reason } | Self::NoLongerFits { reason, .. } => Some(reason),
        }
    }

    /// The size in mm that does fit, for `NoLongerFits` when the kind can say.
    pub fn fits(&self) -> Option<f64> {
        match self {
            Self::NoLongerFits { fits, .. } => *fits,
            _ => None,
        }
    }
}

/// Why an item is [`Status::Lost`].
pub const LOST_REASON: &str = "the item's face is gone: no rule finds its thing any more";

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
    /// How the item stands now: OK, lost or no longer fits.
    pub status: Status,
    /// The kind's own style for it (a print bridge: `floor` or `criss_cross`), for a found item
    /// of a kind that has styles; `None` otherwise.
    pub style: Option<String>,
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
    /// The body as the model shows it, and the item's first face: which item this is.
    pub instance: String,
    pub first: String,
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

/// An item an export from a setup did not apply, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub kind: String,
    /// The body as the model shows it.
    pub body: String,
    /// The item's faces by persistent name.
    pub target: Vec<String>,
    pub reason: String,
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
    /// The items that were refused one by one (the body would not stay valid, a wall would
    /// become too thin); the rest of the setup applied.
    pub skipped: Vec<Skipped>,
}

/// The export's own copy of the model, which kinds add to. The design is not touched.
pub struct ExportCopy<'a> {
    pub state: &'a mut ModelState,
    pub added: Added,
}

impl ExportCopy<'_> {
    /// Add the bodies of one item to the copy, each named `<base> <n>` (the next number for that
    /// base), belonging to the body shown as `host`. The item is refused as a whole, with nothing
    /// added, when the kernel says the body would not stay valid with them: each one is united
    /// with the host on the side and the result must pass the kernel's validity check.
    ///
    /// # Errors
    /// Why the item is refused.
    pub fn add_bodies(&mut self, host: &str, base: &str, bodies: Vec<solidcraft_kernel::Body>) -> Result<(), String> {
        if let Some(h) = self.state.bodies.iter().find(|b| b.name == host).filter(|b| !b.body.is_mesh()) {
            for body in &bodies {
                match solidcraft_kernel::boolean(&h.body, body, solidcraft_kernel::BoolOp::Union) {
                    Ok(Some(united)) => {
                        let wrong = united.validity();
                        if let Some(first) = wrong.first() {
                            return Err(format!("`{host}` would not be a valid solid with it: {first}"));
                        }
                    }
                    Ok(None) => return Err(format!("`{host}` would be empty with it")),
                    Err(e) => return Err(format!("`{host}` would not be a valid solid with it: {e}")),
                }
            }
        }
        let feature = self.state.bodies.iter().find(|b| b.name == host).map_or(0, |b| b.feature);
        for body in bodies {
            let n = self.added.names.iter().filter(|x| x.starts_with(base)).count() + 1;
            let name = format!("{base} {n}");
            self.state.bodies.push(ModelBody::new(name.clone(), body, feature));
            self.added.hosts.push((name.clone(), host.to_string()));
            self.added.names.push(name);
        }
        Ok(())
    }

    /// Say what was left out.
    pub fn warn(&mut self, text: String) {
        self.added.warnings.push(text);
    }

    /// Say that an item was refused, and why: it is in `skipped` and in the warnings.
    pub fn skip(&mut self, kind: &str, entry: &Entry, reason: String) {
        let wall = entry.target.first().map_or("", String::as_str);
        self.added.warnings.push(format!("`{}`: `{kind}` at `{wall}` was not applied: {reason}", entry.instance));
        self.added.skipped.push(Skipped { kind: kind.to_string(), body: entry.instance.clone(), target: entry.target.clone(), reason });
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

    /// Whether a found entry still fits the setup's profile: `Some((reason, fits))` when it
    /// applies but its result would be invalid or too thin, with the size in mm that does fit
    /// when the kind can compute it cheaply. Default: it fits.
    fn no_longer_fits(&self, _cx: &Ctx, _entry: &Entry) -> Option<(String, Option<f64>)> {
        None
    }

    /// The style this kind gives a found entry, as the name `intent.set` takes in `value.text`
    /// (a print bridge: `floor` or `criss_cross`). Default none: the kind has no styles.
    fn style(&self, _cx: &Ctx, _entry: &Entry) -> Option<String> {
        None
    }

    /// Search the exact model for the things this kind's rules find in `cx.mode`.
    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String>;

    /// What to draw for a found entry that is this kind's.
    fn overlay(&self, cx: &Ctx, entry: &Entry) -> Vec<OverlayShape>;

    /// Add what the active entries say to the export's copy. `entries` are this kind's, found
    /// and not switched off, on the bodies being exported. A kind that has nothing to say in
    /// `format` adds nothing.
    ///
    /// An item the kernel would not keep valid (or that would thin a wall below the profile's
    /// minimum) is refused alone: `copy.skip(..)` says so and the other entries still apply.
    fn apply_on_copy(&self, doc: &Document, setup: &IntentSetup, entries: &[&Entry], format: Format, copy: &mut ExportCopy);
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

#[cfg(test)]
pub(crate) mod report_test_limit {
    std::thread_local! {
        pub static LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(solidcraft_doc::manufacturing_intent::MAX_ITEMS) };
    }
    pub struct Guard(pub usize);
    impl Guard {
        pub fn set(limit: usize) -> Self {
            Self(LIMIT.replace(limit))
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            LIMIT.set(self.0);
        }
    }
}

/// Every thing the kinds find in `setup`'s process on the bodies it covers, with the user's
/// choice for each, then the saved items whose thing is not found now. `only` limits it to one
/// kind. Changes nothing. For a setup whose process is none no kind has anything to say.
pub fn report(doc: &Document, state: &ModelState, setup: &IntentSetup, only: Option<&str>) -> Result<Vec<Entry>, String> {
    #[cfg(test)]
    let limit = report_test_limit::LIMIT.get();
    #[cfg(not(test))]
    let limit = solidcraft_doc::manufacturing_intent::MAX_ITEMS;
    let mut out: Vec<Entry> = Vec::new();
    let intent = &doc.manufacturing_intent;
    let mode = setup.process;
    let cx = Ctx::of(doc, state, setup);
    for k in kinds() {
        if only.is_some_and(|o| o != k.id()) || !k.modes().contains(&mode) {
            continue;
        }
        let mut matched: BTreeSet<(String, String)> = BTreeSet::new();
        // Only the bodies the setup covers are searched: the kernel is never asked about the others.
        let found = match &setup.target {
            SetupTarget::Design => k.detect(&cx)?,
            SetupTarget::Body { .. } => {
                let mut scoped = state.clone();
                scoped.bodies.retain(|b| setup.target.includes(b.definition_name()));
                k.detect(&Ctx { state: &scoped, ..Ctx::of(doc, state, setup) })?
            }
        };
        for s in found {
            if !setup.target.includes(&s.body) {
                continue;
            }
            let first = s.target.first().cloned().unwrap_or_default();
            let saved = intent.item(k.id(), &s.body, &first);
            let choice = saved.map_or(IntentState::Auto, |x| x.state);
            let visible = saved.is_none_or(|x| x.visible);
            matched.insert((s.body.clone(), first));
            // The limit caps the suggestions listed from the search. A thing the user saved a
            // choice for is always listed, so an export can apply it (or report it lost).
            if saved.is_none() && out.len() >= limit {
                continue;
            }
            let mut entry = Entry {
                kind: k.id().to_string(),
                instance: s.instance.clone(),
                body: s.body.clone(),
                target: s.target.clone(),
                state: choice,
                visible,
                detected: true,
                active: choice != IntentState::Off,
                suggestion: Some(s),
                status: Status::Ok,
                style: None,
            };
            if let Some((reason, fits)) = k.no_longer_fits(&cx, &entry) {
                entry.status = Status::NoLongerFits { reason, fits };
            }
            entry.style = k.style(&cx, &entry);
            out.push(entry);
        }
        for x in intent.items.iter().filter(|x| x.kind == k.id() && (x.target.body.is_empty() || setup.target.includes(&x.target.body))) {
            let first = x.target.faces.first().cloned().unwrap_or_default();
            // An item saved without a body is held by its face name alone.
            let found =
                if x.target.body.is_empty() { matched.iter().any(|(_, f)| *f == first) } else { matched.contains(&(x.target.body.clone(), first)) };
            if !found {
                // An `on` the search does not find stands on what was picked (a kind that can
                // build it again does); anything else is only listed.
                let restored = (x.state == IntentState::On)
                    .then(|| cx.state.bodies.iter().find(|b| b.definition_name() == x.target.body).and_then(|b| k.restore(&cx, b, &x.target.faces)))
                    .flatten();
                let mut entry = Entry {
                    kind: x.kind.clone(),
                    instance: restored.as_ref().map_or_else(|| x.target.body.clone(), |r| r.instance.clone()),
                    body: x.target.body.clone(),
                    target: x.target.faces.clone(),
                    state: x.state,
                    visible: x.visible,
                    detected: false,
                    active: restored.is_some(),
                    suggestion: restored,
                    status: Status::Ok,
                    style: None,
                };
                if entry.suggestion.is_none() {
                    entry.status = Status::Lost { reason: LOST_REASON.to_string() };
                } else if let Some((reason, fits)) = k.no_longer_fits(&cx, &entry) {
                    entry.status = Status::NoLongerFits { reason, fits };
                }
                entry.style = k.style(&cx, &entry);
                out.push(entry);
            }
        }
    }
    Ok(out)
}

/// [`report`] for the design's active setup (nothing when none is active).
pub fn report_active(doc: &Document, state: &ModelState, only: Option<&str>) -> Result<Vec<Entry>, String> {
    match doc.active_setup() {
        Some(setup) => report(doc, state, setup, only),
        None => Ok(Vec::new()),
    }
}

/// What the view draws for the active setup: one entry's shapes for each thing found.
pub fn overlays(doc: &Document, state: &ModelState) -> Result<Overlays, String> {
    let Some(setup) = doc.active_setup() else { return Ok(Overlays::default()) };
    Ok(overlays_of(doc, state, setup, &report(doc, state, setup, None)?))
}

/// [`overlays`] for a report already made (`entries` as [`report`] returned them for the same
/// design, state and setup).
pub fn overlays_of(doc: &Document, state: &ModelState, setup: &IntentSetup, entries: &[Entry]) -> Overlays {
    let cx = Ctx::of(doc, state, setup);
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
            out.items.push(Overlay {
                kind: e.kind.clone(),
                instance: e.instance.clone(),
                first: e.target.first().cloned().unwrap_or_default(),
                active: e.active,
                shapes,
            });
        }
    }
    out
}

/// The items of a report that are [`Status::Lost`] and not switched off (their face is gone, or
/// no rule finds the thing any more, and no pick rebuilds it). An export from the setup stops on
/// them unless told to go on.
pub fn lost(entries: &[Entry]) -> Vec<&Entry> {
    entries.iter().filter(|e| matches!(e.status, Status::Lost { .. }) && e.state != IntentState::Off).collect()
}

/// The one export hook: apply `setup`'s intent to `state`, the export's own copy of the model.
/// It is called only for an export from a setup (`intent.setup.export`); File > Export and the
/// other exports write the design as it is. `bodies` is the export's body list (empty: all); the
/// bodies added for listed bodies are for the caller to add to its list ([`Added::names`]). Items
/// that would not keep the body valid are refused one by one ([`Added::skipped`]). The design is
/// not touched.
pub fn apply_on_copy(doc: &Document, state: &mut ModelState, bodies: &[String], format: Format, setup: &IntentSetup) -> Result<Added, String> {
    if setup.process.is_none() {
        return Ok(Added::default());
    }
    let entries = report(doc, state, setup, None)?;
    let mut copy = ExportCopy { state, added: Added::default() };
    for k in kinds() {
        let mine: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.kind == k.id() && e.active && e.suggestion.is_some() && (bodies.is_empty() || bodies.contains(&e.instance)))
            .collect();
        // An item that no longer fits is skipped with its report; the rest still applies.
        let (misfits, mine): (Vec<&Entry>, Vec<&Entry>) = mine.into_iter().partition(|e| matches!(e.status, Status::NoLongerFits { .. }));
        for e in misfits {
            copy.skip(k.id(), e, e.status.reason().unwrap_or_default().to_string());
        }
        if !mine.is_empty() {
            k.apply_on_copy(doc, setup, &mine, format, &mut copy);
        }
    }
    Ok(copy.added)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
