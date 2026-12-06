//! Transient plugin viewport overlays and playback timeline state (`viewport@0.1`, RFC 0015 §3).
//!
//! Layers and timelines live on [`AppState`] outside the `.sc` document and undo stack.
//! Every mutation stages inside the active plugin transaction so failures/cancellations roll back
//! cleanly, and per-plugin RFC 0015 §3 aggregate budgets (layers, vertices, bytes, labels) are
//! enforced across all layers owned by one plugin.

use super::*;
use craft_plugin::viewport::{BudgetUsage, Layer, MAX_LAYERS_PER_PLUGIN, Timeline, validate_id};

fn caller_id(session: &Session) -> craft_plugin::Result<String> {
    session
        .plugin_state
        .viewport_caller
        .clone()
        .filter(|id| valid_id(id))
        .ok_or_else(|| HostError::PermissionDenied { permission: "viewport@0.1 capability is not granted".into() })
}

pub(super) fn set_layer(session: Option<&mut Session>, layer: &Layer) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "viewport".into(), reason: "no active transaction".into() })?;
    let plugin = caller_id(session)?;
    let incoming_usage = layer.validate()?;

    let existing = session.plugin_state.viewport_layers.get(&plugin);
    let replacing = existing.is_some_and(|layers| layers.contains_key(&layer.id));
    let existing_count = existing.map_or(0, BTreeMap::len);
    if !replacing && existing_count >= MAX_LAYERS_PER_PLUGIN {
        return Err(HostError::LimitExceeded { limit: format!("viewport layer count ({MAX_LAYERS_PER_PLUGIN} layers per plugin)") });
    }

    // Check aggregate RFC 0015 §3 budgets across all layers owned by this plugin.
    let mut total = incoming_usage;
    if let Some(layers) = existing {
        for (id, other) in layers {
            if id != &layer.id {
                total = total.checked_add(other.budget_usage())?;
            }
        }
    }
    total.check_within_limits()?;

    session.plugin_state.viewport_layers.entry(plugin).or_default().insert(layer.id.clone(), layer.clone());
    session.plugin_state.bump_viewport_revision();
    Ok(())
}

pub(super) fn remove_layer(session: Option<&mut Session>, id: &str) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "viewport".into(), reason: "no active transaction".into() })?;
    let plugin = caller_id(session)?;
    validate_id("viewport.layer.id", id)?;

    let mut changed = false;
    if let Some(layers) = session.plugin_state.viewport_layers.get_mut(&plugin) {
        if layers.remove(id).is_some() {
            changed = true;
        }
        if layers.is_empty() {
            session.plugin_state.viewport_layers.remove(&plugin);
        }
    }
    if changed {
        session.plugin_state.bump_viewport_revision();
    }
    Ok(())
}

pub(super) fn clear_layers(session: Option<&mut Session>) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "viewport".into(), reason: "no active transaction".into() })?;
    let plugin = caller_id(session)?;
    session.plugin_state.clear_viewport_for(&plugin);
    Ok(())
}

pub(super) fn set_timeline(session: Option<&mut Session>, timeline: Option<&Timeline>) -> craft_plugin::Result<()> {
    let session = session.ok_or_else(|| HostError::InvalidInput { field: "viewport".into(), reason: "no active transaction".into() })?;
    let plugin = caller_id(session)?;
    match timeline {
        Some(timeline) => {
            timeline.validate()?;
            session.plugin_state.viewport_timeline = Some((plugin, timeline.clone()));
            session.plugin_state.bump_viewport_revision();
        }
        None => {
            if session.plugin_state.viewport_timeline.as_ref().is_some_and(|(owner, _)| owner == &plugin) {
                session.plugin_state.viewport_timeline = None;
                session.plugin_state.bump_viewport_revision();
            }
        }
    }
    Ok(())
}

/// Compute aggregate budget usage for all layers currently retained by `plugin`.
pub fn plugin_budget_usage(state: &AppState, plugin: &str) -> BudgetUsage {
    let Some(layers) = state.viewport_layers.get(plugin) else {
        return BudgetUsage::default();
    };
    let mut usage = BudgetUsage::default();
    for layer in layers.values() {
        let u = layer.budget_usage();
        usage.vertices = usage.vertices.saturating_add(u.vertices);
        usage.buffer_bytes = usage.buffer_bytes.saturating_add(u.buffer_bytes);
        usage.labels = usage.labels.saturating_add(u.labels);
    }
    usage
}

impl AppState {
    pub(crate) fn bump_viewport_revision(&mut self) {
        self.viewport_revision = self.viewport_revision.wrapping_add(1);
    }

    /// Drop every plugin viewport layer and timeline (called on document close / open / new).
    pub fn clear_viewport(&mut self) {
        let had = !self.viewport_layers.is_empty() || self.viewport_timeline.is_some();
        self.viewport_layers.clear();
        self.viewport_timeline = None;
        if had {
            self.bump_viewport_revision();
        }
    }

    /// Drop viewport layers and timeline owned by one plugin (disable / uninstall / clear-layers).
    pub fn clear_viewport_for(&mut self, plugin_id: &str) {
        let mut changed = self.viewport_layers.remove(plugin_id).is_some();
        if self.viewport_timeline.as_ref().is_some_and(|(owner, _)| owner == plugin_id) {
            self.viewport_timeline = None;
            changed = true;
        }
        if changed {
            self.bump_viewport_revision();
        }
    }
}

impl Session {
    /// All retained plugin viewport layers belonging to enabled plugins.
    pub fn plugin_viewport_layers(&self) -> Vec<(&str, &Layer)> {
        self.plugin_state
            .viewport_layers
            .iter()
            .filter(|(plugin, _)| !self.disabled_plugins.contains(*plugin))
            .flat_map(|(plugin, layers)| layers.values().map(move |layer| (plugin.as_str(), layer)))
            .collect()
    }

    /// Active plugin playback timeline, if its owner plugin is enabled.
    pub fn plugin_viewport_timeline(&self) -> Option<(&str, &Timeline)> {
        self.plugin_state
            .viewport_timeline
            .as_ref()
            .filter(|(owner, _)| !self.disabled_plugins.contains(owner))
            .map(|(owner, timeline)| (owner.as_str(), timeline))
    }

    /// Toggle visibility of one retained overlay layer from the viewport UI without dirtying the design.
    pub fn set_plugin_viewport_layer_visible(&mut self, plugin_id: &str, layer_id: &str, visible: bool) -> bool {
        if let Some(layer) = self.plugin_state.viewport_layers.get_mut(plugin_id).and_then(|layers| layers.get_mut(layer_id))
            && layer.visible != visible
        {
            layer.visible = visible;
            self.plugin_state.bump_viewport_revision();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_plugin::viewport::{ColorRole, MAX_TOTAL_VERTICES, MotionStudySync, Paint, PolylineSequence, Primitive, TimelineMarker};

    fn make_host(session: Session, caller: Option<&str>) -> SolidCraftHost {
        let mut session = session;
        session.plugin_state.viewport_caller = caller.map(String::from);
        SolidCraftHost {
            session,
            input_folders: Vec::new(),
            transaction: None,
            sketch_exits: Vec::new(),
            view: None,
            groups: BTreeSet::new(),
            file_folders: Vec::new(),
            file_read_folders: Vec::new(),
            evaluation: None,
            forms: Vec::new(),
            form_source: None,
            messages: Vec::new(),
            usage: None,
            user_data: None,
        }
    }

    fn sample_layer(id: &str, verts: usize) -> Layer {
        let point_count = verts.max(2);
        Layer {
            id: id.into(),
            title: format!("Layer {id}"),
            visible: true,
            pickable: false,
            primitives: vec![Primitive::PolylineSequence(PolylineSequence {
                id: format!("seq:{id}"),
                frame_times: vec![0.0],
                point_count: point_count as u32,
                positions: vec![0.0; point_count * 3],
                scalars: None,
                closed: false,
                paint: Paint::Role(ColorRole::Accent),
                radius_mm: 1.5,
                min_width_px: 1.5,
                depth_test: true,
            })],
        }
    }

    fn sample_timeline() -> Timeline {
        Timeline {
            duration: 2.0,
            unit: "s".into(),
            looping: true,
            default_speed: 1.0,
            markers: vec![TimelineMarker { time: 1.0, label: "Mid".into(), role: ColorRole::Ok }],
            motion_sync: Some(MotionStudySync { study_name: "Winch".into(), start_step: 0.0, end_step: 10.0 }),
        }
    }

    #[test]
    fn commit_retains_layers_without_dirtying_doc_or_undo() {
        let session = Session::default();
        let undo_before = session.undo.len();
        let dirty_before = session.is_dirty();
        let mut host = make_host(session, Some("rope"));
        host.begin_transaction().unwrap();
        host.viewport_set_layer(&sample_layer("rope-sim", 4)).unwrap();
        host.viewport_set_timeline(Some(&sample_timeline())).unwrap();
        host.commit_transaction().unwrap();

        assert_eq!(host.session.plugin_viewport_layers().len(), 1);
        assert_eq!(host.session.plugin_viewport_timeline().map(|(o, _)| o), Some("rope"));
        assert!(host.session.plugin_state.viewport_revision >= 2);
        assert_eq!(host.session.undo.len(), undo_before, "viewport overlays never push undo");
        assert_eq!(host.session.is_dirty(), dirty_before, "viewport overlays never dirty the design");
    }

    #[test]
    fn rollback_discards_staged_layers_and_timeline() {
        let mut host = make_host(Session::default(), Some("rope"));
        host.begin_transaction().unwrap();
        host.viewport_set_layer(&sample_layer("rope-sim", 4)).unwrap();
        host.viewport_set_timeline(Some(&sample_timeline())).unwrap();
        host.rollback_transaction().unwrap();

        assert!(host.session.plugin_viewport_layers().is_empty());
        assert!(host.session.plugin_viewport_timeline().is_none());
        assert_eq!(host.session.plugin_state.viewport_revision, 0);
    }

    #[test]
    fn enforces_aggregate_layer_and_vertex_budgets() {
        let mut host = make_host(Session::default(), Some("rope"));
        host.begin_transaction().unwrap();
        for i in 0..MAX_LAYERS_PER_PLUGIN {
            host.viewport_set_layer(&sample_layer(&format!("layer-{i}"), 2)).unwrap();
        }
        // Replacing an existing layer is still allowed.
        host.viewport_set_layer(&sample_layer("layer-0", 3)).unwrap();
        // Adding a 17th distinct layer is rejected.
        let err = host.viewport_set_layer(&sample_layer("layer-overflow", 2)).unwrap_err();
        assert!(matches!(err, HostError::LimitExceeded { .. }), "{err}");
        host.rollback_transaction().unwrap();

        // Aggregate vertex budget across two layers > MAX_TOTAL_VERTICES is rejected.
        let mut host = make_host(Session::default(), Some("rope"));
        host.begin_transaction().unwrap();
        host.viewport_set_layer(&sample_layer("a", MAX_TOTAL_VERTICES / 2 + 10)).unwrap();
        let err = host.viewport_set_layer(&sample_layer("b", MAX_TOTAL_VERTICES / 2 + 10)).unwrap_err();
        assert!(matches!(err, HostError::LimitExceeded { .. }), "{err}");
        // Replacing layer "a" stays within budget.
        host.viewport_set_layer(&sample_layer("a", 10)).unwrap();
        host.commit_transaction().unwrap();
        assert_eq!(plugin_budget_usage(&host.session.plugin_state, "rope").vertices, 10);
    }

    #[test]
    fn clears_on_document_replace_and_filters_disabled_plugins() {
        let mut host = make_host(Session::default(), Some("rope"));
        host.begin_transaction().unwrap();
        host.viewport_set_layer(&sample_layer("rope-sim", 4)).unwrap();
        host.viewport_set_timeline(Some(&sample_timeline())).unwrap();
        host.commit_transaction().unwrap();

        let mut session = host.session;
        session.disabled_plugins.insert("rope".into());
        assert!(session.plugin_viewport_layers().is_empty());
        assert!(session.plugin_viewport_timeline().is_none());

        session.disabled_plugins.remove("rope");
        assert_eq!(session.plugin_viewport_layers().len(), 1);

        session.replace_design(Session::default());
        assert!(session.plugin_viewport_layers().is_empty());
        assert!(session.plugin_viewport_timeline().is_none());
    }

    #[test]
    fn plugin_cannot_clear_another_plugins_timeline_or_layers() {
        let mut host = make_host(Session::default(), Some("alpha"));
        host.begin_transaction().unwrap();
        host.viewport_set_layer(&sample_layer("l1", 4)).unwrap();
        host.viewport_set_timeline(Some(&sample_timeline())).unwrap();
        host.commit_transaction().unwrap();

        let mut host = make_host(host.session, Some("beta"));
        host.begin_transaction().unwrap();
        host.viewport_clear_layers().unwrap();
        host.viewport_set_timeline(None).unwrap();
        host.commit_transaction().unwrap();

        assert_eq!(host.session.plugin_viewport_layers().len(), 1);
        assert_eq!(host.session.plugin_viewport_timeline().map(|(o, _)| o), Some("alpha"));
    }

    #[test]
    fn rejects_calls_without_viewport_capability() {
        let mut host = make_host(Session::default(), None);
        host.begin_transaction().unwrap();
        assert!(matches!(host.viewport_set_layer(&sample_layer("l1", 2)), Err(HostError::PermissionDenied { .. })));
        assert!(matches!(host.viewport_set_timeline(None), Err(HostError::PermissionDenied { .. })));
        host.rollback_transaction().unwrap();
    }
}
