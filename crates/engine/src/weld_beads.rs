//! Weld beads in the view: each saved weld's bead bodies, built from its record on the model as
//! it is now (so they follow moved parts), weld blue. Display only: no timeline feature, no body
//! of the design, never saved. Hiding a weld (its eye in the Welds folder) is not saved either.
use crate::Session;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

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
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    build(settings, &parts)
}

/// `beads` as the view's bodies of the weld named `name`: weld blue, "W1 fillet 1".
fn named(name: &str, kind: &str, beads: Vec<Body>) -> Vec<ModelBody> {
    beads.into_iter().enumerate().map(|(k, bead)| ModelBody::new(format!("{name} {kind} {}", k + 1), bead.with_color(Some(WELD_BLUE)), 0)).collect()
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
        if self.doc.welds.is_empty() {
            return world;
        }
        let Ok(mut held) = self.weld_beads.lock() else { return world };
        let held = &mut *held;
        held.built.retain(|id, _| self.doc.welds.iter().any(|w| w.id == *id));
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        // beads are current while the session's model is the one they were built on (the view may
        // draw a copy of it, an opened design's picture: no reason to build them again)
        let model = self.model.state();
        let mut live = Vec::new();
        let mut rebuilt = false;
        for weld in &self.doc.welds {
            let name = weld.name();
            let current = held
                .built
                .get(&weld.id)
                .is_some_and(|b| b.world.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &model)) && b.settings == weld.settings && b.name == name);
            if !current {
                rebuilt = true;
                let mut beads = build(&weld.settings, &parts).map(|beads| named(&name, &weld.settings.weld_type, beads));
                // the beads the weld was placed with stay when they cannot be rebuilt here
                if beads.is_err()
                    && let Some(kept) = held.built.remove(&weld.id)
                    && kept.settings == weld.settings
                    && kept.name == name
                    && kept.beads.as_ref().is_ok_and(|v| !v.is_empty())
                {
                    beads = kept.beads;
                }
                held.built.insert(weld.id, Built { world: Arc::downgrade(&model), settings: weld.settings.clone(), name, beads });
            }
            if !held.folder_hidden
                && !held.hidden.contains(&weld.id)
                && held.built.get(&weld.id).is_some_and(|b| b.beads.as_ref().is_ok_and(|v| !v.is_empty()))
            {
                live.push(weld.id);
            }
        }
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
