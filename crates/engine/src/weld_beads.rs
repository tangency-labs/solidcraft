//! Weld beads in the view: each saved weld's bead bodies, built from its record on the model as
//! it is now (so they follow moved parts), weld blue. Display only: no timeline feature, no body
//! of the design, never saved. Hiding a weld (its eye in the Welds folder) is not saved either.
use crate::Session;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldPick, WeldSettings};
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

/// Weld blue ([`solidcraft_doc::weld_process::BLUE`]) as the view's colour.
const WELD_BLUE: [f32; 3] = {
    let [r, g, b] = solidcraft_doc::weld_process::BLUE;
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
};

/// The beads of the welds, kept while the model and the welds stay as they were.
#[derive(Default)]
pub struct WeldBeads {
    /// Welds whose beads are hidden.
    hidden: BTreeSet<u64>,
    /// The Welds folder's eye is closed: no bead is drawn.
    folder_hidden: bool,
    /// Per weld: what its beads were built from, and the beads or why there are none.
    built: BTreeMap<u64, Built>,
    /// The last world shown with beads: the world, the welds drawn, and the result (the same Arc
    /// while nothing changes, so the view's caches see the same state).
    shown: Option<(Weak<ModelState>, Vec<u64>, Arc<ModelState>)>,
    /// Beads are being built on a thread of their own ([`Session::with_weld_beads_soon`]).
    building: bool,
    /// The beads the weld tool last previewed: the model and the weld they were built from.
    /// Placing exactly that weld on that model takes them as they are ([`Session::keep_weld_preview`]).
    previewed: Option<(Weak<ModelState>, WeldSettings, Vec<Body>)>,
}

struct Built {
    world: Weak<ModelState>,
    settings: WeldSettings,
    name: String,
    beads: Result<Vec<ModelBody>, String>,
}

/// The bead bodies of `settings` among the model's bodies `parts` (by name), or why none.
pub(crate) fn build(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Vec<Body>, String> {
    solidcraft_doc::weld_build::build_weld(settings, parts).map(|built| built.bodies).map_err(|e| e.to_string())
}

/// The beads of `settings` on the model `world` (the slow half of [`Session::weld_preview`], which
/// may run off the window thread).
pub fn build_weld_preview(settings: &WeldSettings, world: &ModelState) -> Result<Vec<Body>, String> {
    build_weld_preview_noted(settings, world).map(|(beads, _)| beads)
}

/// [`build_weld_preview`] with what the weld tool tells the user about the weld that built (a
/// size that did not fit and was made smaller, say), in words.
pub fn build_weld_preview_noted(settings: &WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Vec<String>), String> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::build_weld(settings, &parts)
        .map(|built| {
            let notes = built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text).collect();
            (built.bodies, notes)
        })
        .map_err(|e| e.to_string())
}

/// A weld's preview ([`build_weld_preview_saving`]).
#[derive(Default)]
pub struct WeldPreview {
    pub beads: Vec<Body>,
    /// The builder's notices, as text.
    pub notes: Vec<String>,
    /// The length of the weld's path where its builder tells it (6a, the panel's Length section).
    pub path_length: Option<f64>,
    /// The straight run a From/To is laid along, from the end its start is measured from (6a,
    /// the From/To drag arrows).
    pub path_run: Option<[[f64; 3]; 2]>,
    /// The lengths of an intermittent row in space, one entry per side built, with the run they
    /// are laid along from the end they are measured from (6d, picked and dragged in the view).
    pub sections: Vec<([[f64; 3]; 2], Vec<solidcraft_doc::weld_fillet::PlacedSection>)>,
}

/// [`build_weld_preview_noted`], saving in `settings` the start its From/To or intermittent
/// lengths chose afresh (a `start` pick, T345), for OK to place with the weld; with what the
/// builder tells of the weld's path.
pub fn build_weld_preview_saving(settings: &mut WeldSettings, world: &ModelState) -> Result<WeldPreview, String> {
    use solidcraft_doc::weld_build::WeldNotice;
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::build_saving_start(settings, &parts)
        .map(|built| WeldPreview {
            notes: built.notices.iter().filter_map(WeldNotice::text).collect(),
            path_length: built.notices.iter().find_map(|n| match n {
                WeldNotice::PathLength { length } => Some(*length),
                _ => None,
            }),
            path_run: built.notices.iter().find_map(|n| match n {
                WeldNotice::PathRun { ends } => Some(*ends),
                _ => None,
            }),
            sections: built
                .notices
                .iter()
                .filter_map(|n| match n {
                    WeldNotice::Sections { run, sections } => Some((*run, sections.clone())),
                    _ => None,
                })
                .collect(),
            beads: built.bodies,
        })
        .map_err(|e| e.to_string())
}

/// [`build`], saving in `settings` the start it chose afresh ([`build_weld_preview_saving`]).
pub(crate) fn build_saving_start(settings: &mut WeldSettings, parts: &[(&str, &Body)]) -> Result<Vec<Body>, String> {
    solidcraft_doc::weld_build::build_saving_start(settings, parts).map(|built| built.bodies).map_err(|e| e.to_string())
}

/// The shape of the groove a butt weld of `settings` lies in, as the two plates are cut on the
/// model `world` (one of [`solidcraft_doc::weld::GROOVES`]); `None` for another weld type or
/// picks that name no pair of plates. Slow like the preview: for a thread of its own.
pub fn weld_groove_shape(settings: &WeldSettings, world: &ModelState) -> Option<&'static str> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::groove_shape_of(settings, &parts)
}

/// Whether a fillet weld of `settings` runs closed round its joint on the model `world` (a ring
/// round a stud, a rod or a tube): all around by itself, with no ends and no other side. False
/// for another weld type. For a thread of its own, like the preview.
pub fn weld_runs_closed(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::fillet_runs_closed(settings, &parts)
}

/// `beads` as the view's bodies of the weld named `name`: weld blue, "W1 fillet 1".
fn named(name: &str, kind: &str, beads: Vec<Body>) -> Vec<ModelBody> {
    beads.into_iter().enumerate().map(|(k, bead)| ModelBody::new(format!("{name} {kind} {}", k + 1), bead.with_color(Some(WELD_BLUE)), 0)).collect()
}

/// A weld whose beads have to be built again: on another model, or with other settings.
#[derive(Clone)]
struct Stale {
    id: u64,
    settings: WeldSettings,
    name: String,
}

/// Keep `beads`, built for `weld` on the model `model`. The beads the weld was placed with stay
/// when they cannot be rebuilt.
fn keep_rebuilt(held: &mut WeldBeads, weld: Stale, beads: Result<Vec<ModelBody>, String>, model: &Arc<ModelState>) {
    let mut beads = beads;
    if beads.is_err()
        && let Some(kept) = held.built.remove(&weld.id)
        && kept.settings == weld.settings
        && kept.name == weld.name
        && kept.beads.as_ref().is_ok_and(|v| !v.is_empty())
    {
        beads = kept.beads;
    }
    held.built.insert(weld.id, Built { world: Arc::downgrade(model), settings: weld.settings, name: weld.name, beads });
}

/// Says the build off the window thread is over when its thread ends, however it ends.
struct Building(Arc<Mutex<WeldBeads>>);

impl Drop for Building {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            held.building = false;
            held.shown = None;
        }
    }
}

/// Build the beads of `stale` on `world` (the session's model `model` as the view draws it) on a
/// thread of their own, each kept in `shared` as it is ready. False where no thread can be
/// started (the web build): the caller then builds them in place.
fn start_building(shared: &Arc<Mutex<WeldBeads>>, world: &Arc<ModelState>, model: &Arc<ModelState>, stale: &[Stale]) -> bool {
    let (shared, world, model) = (shared.clone(), world.clone(), model.clone());
    let stale = stale.to_vec();
    std::thread::Builder::new()
        .name("weld-beads".into())
        .spawn(move || {
            let done = Building(shared);
            let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            for weld in stale {
                let beads = build(&weld.settings, &parts).map(|beads| named(&weld.name, &weld.settings.weld_type, beads));
                let Ok(mut held) = done.0.lock() else { return };
                keep_rebuilt(&mut held, weld, beads, &model);
                held.shown = None;
            }
        })
        .is_ok()
}

impl Session {
    /// Keep `beads`, built on `world` as weld `id` was placed, as its beads in the view: they are
    /// drawn as they are, and stay when a later rebuild on the view's model fails (weld playground:
    /// the bead seen at OK is the bead drawn).
    pub(crate) fn keep_weld_beads(&self, id: u64, _world: &Arc<ModelState>, beads: Vec<Body>) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let name = weld.name();
        let beads = Ok(named(&name, &weld.settings.weld_type, beads));
        if let Ok(mut held) = self.weld_beads.lock() {
            held.built.insert(id, Built { world: Arc::downgrade(&self.model.state()), settings: weld.settings.clone(), name, beads });
            held.shown = None;
        }
    }

    /// Keep `beads`, built off the window thread as the preview of `settings` on `world`: placing
    /// exactly that weld on that model (OK in the weld tool) then takes them as they are, and
    /// the bead is not built a second time on the window thread.
    pub fn keep_weld_preview(&self, settings: WeldSettings, world: &Arc<ModelState>, beads: Vec<Body>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.previewed = Some((Arc::downgrade(world), settings, beads));
        }
    }

    /// The beads kept by [`Session::keep_weld_preview`], when they are the beads of `settings`
    /// on `world`, and the `start` picks the preview saved (T345), for the weld to keep.
    pub(crate) fn previewed_weld_beads(&self, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<(Vec<Body>, Option<Vec<WeldPick>>)> {
        let held = self.weld_beads.lock().ok()?;
        let (built_on, built_from, beads) = held.previewed.as_ref()?;
        let start = built_from.picks.get("start").cloned();
        // the groove's name builds nothing: the bead follows the plates as they are cut; nor does
        // a start the preview chose afresh, which the weld asked for has not got yet
        let same = {
            let mut built_from = built_from.clone();
            built_from.groove.clone_from(&settings.groove);
            if !settings.picks.contains_key("start") {
                built_from.picks.remove("start");
            }
            built_from == *settings
        };
        (same && built_on.upgrade().is_some_and(|w| Arc::ptr_eq(&w, world))).then(|| (beads.clone(), start))
    }

    /// The beads `weld.create` with `params` would place on the model as it is now (the Weld
    /// panel's preview while it is filled in), or why it would place none. No picks: no beads.
    pub fn weld_preview(&self, params: &serde_json::Value) -> Result<Vec<Body>, String> {
        match self.weld_preview_plan(params)? {
            Some((settings, world)) => build_weld_preview(&settings, &world),
            None => Ok(Vec::new()),
        }
    }

    /// What [`Session::weld_preview`] builds, read quickly: the weld's settings and the model, or
    /// None when it has no picks; why not when `params` are not a weld.
    pub fn weld_preview_plan(&self, params: &serde_json::Value) -> Result<Option<(WeldSettings, Arc<ModelState>)>, String> {
        let settings = crate::cmd::weld::settings_of(self, params).map_err(|e| e.to_string())?;
        if settings.picks.values().all(Vec::is_empty) {
            return Ok(None);
        }
        let world = self.world_state().map_err(|e| e.to_string())?;
        Ok(Some((settings, world)))
    }

    /// `world` with the beads of the shown welds added, weld blue, each named after its weld
    /// ("W1 fillet 1"). A weld that cannot be built adds nothing ([`Session::weld_problem`]).
    pub fn with_weld_beads(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, false)
    }

    /// [`Session::with_weld_beads`] for the window thread: beads that have to be built again (the
    /// model changed under them, a design with welds was opened) are built on a thread of their
    /// own, and until they are ready each weld is drawn with the beads it had.
    /// [`Session::weld_beads_building`] says when to look again. Where no thread can be started
    /// (the web build) they are built in place.
    pub fn with_weld_beads_soon(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, true)
    }

    /// Whether beads are being built off the window thread ([`Session::with_weld_beads_soon`]).
    pub fn weld_beads_building(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.building)
    }

    fn weld_beads_on(&self, world: Arc<ModelState>, soon: bool) -> Arc<ModelState> {
        if self.doc.welds.is_empty() {
            return world;
        }
        let Ok(mut held) = self.weld_beads.lock() else { return world };
        let held = &mut *held;
        held.built.retain(|id, _| self.doc.welds.iter().any(|w| w.id == *id));
        // beads are current while the session's model is the one they were built on (the view may
        // draw a copy of it, an opened design's picture: no reason to build them again)
        let model = self.model.state();
        let stale: Vec<Stale> = self
            .doc
            .welds
            .iter()
            .filter_map(|weld| {
                let name = weld.name();
                let current = held
                    .built
                    .get(&weld.id)
                    .is_some_and(|b| b.world.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &model)) && b.settings == weld.settings && b.name == name);
                (!current).then(|| Stale { id: weld.id, settings: weld.settings.clone(), name })
            })
            .collect();
        let mut rebuilt = false;
        // one build runs off the window thread at a time: until it is done the welds are drawn as
        // they are, and what is stale when it ends is built after it
        let waits = soon && held.building;
        if !stale.is_empty() && !waits {
            if soon && start_building(&self.weld_beads, &world, &model, &stale) {
                held.building = true;
            } else {
                rebuilt = true;
                let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
                for weld in stale {
                    let beads = build(&weld.settings, &parts).map(|beads| named(&weld.name, &weld.settings.weld_type, beads));
                    keep_rebuilt(held, weld, beads, &model);
                }
            }
        }
        let live: Vec<u64> = self
            .doc
            .welds
            .iter()
            .map(|weld| weld.id)
            .filter(|id| !held.folder_hidden && !held.hidden.contains(id) && held.built.get(id).is_some_and(|b| b.beads.as_ref().is_ok_and(|v| !v.is_empty())))
            .collect();
        if live.is_empty() {
            return world;
        }
        if let Some((w, drawn, shown)) = &held.shown
            && !rebuilt
            && w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world))
            && *drawn == live
        {
            return shown.clone();
        }
        let mut st = (*world).clone();
        for id in &live {
            if let Some(Ok(beads)) = held.built.get(id).map(|b| &b.beads) {
                st.bodies.extend(beads.iter().cloned());
            }
        }
        let shown = Arc::new(st);
        held.shown = Some((Arc::downgrade(&world), live, shown.clone()));
        shown
    }

    /// Why weld `id` has no beads on the model as last drawn, if it has none.
    pub fn weld_problem(&self, id: u64) -> Option<String> {
        self.weld_beads.lock().ok()?.built.get(&id).and_then(|b| b.beads.as_ref().err().cloned())
    }

    /// The weld whose bead the view drew as body `name`.
    pub fn weld_of_body(&self, name: &str) -> Option<u64> {
        let held = self.weld_beads.lock().ok()?;
        held.built.iter().find(|(_, b)| b.beads.as_ref().is_ok_and(|v| v.iter().any(|bead| bead.name == name))).map(|(id, _)| *id)
    }

    /// Whether weld `id`'s beads are hidden (its own eye).
    pub fn weld_hidden(&self, id: u64) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.hidden.contains(&id))
    }

    /// Hide or show weld `id`'s beads.
    pub fn set_weld_hidden(&self, id: u64, hidden: bool) {
        if let Ok(mut held) = self.weld_beads.lock() {
            if hidden {
                held.hidden.insert(id);
            } else {
                held.hidden.remove(&id);
            }
        }
    }

    /// Whether the Welds folder's eye is closed.
    pub fn welds_folder_hidden(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.folder_hidden)
    }

    /// Hide or show every weld's beads (the Welds folder's eye).
    pub fn set_welds_folder_hidden(&self, hidden: bool) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.folder_hidden = hidden;
        }
    }
}
