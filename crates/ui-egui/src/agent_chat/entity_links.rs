//! Clickable part and entity links inside assistant Markdown replies (#30).
//!
//! Builds an [`EntityIndex`] from the active design (occurrences/components, bodies, joints,
//! features, and sketches) plus open document tabs as a fallback, matches entity names longest-first
//! inside Markdown spans without altering character text, and applies viewport hover preview and
//! click navigation.

use solidcraft_engine::geom::SliceSort as _;
use std::collections::HashMap;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, apply_point};
use solidcraft_engine::geom::Aabb3;

use crate::SolveApp;

/// Minimum character length for matching an entity name outside backticks.
const MIN_PROSE_CHARS: usize = 3;

/// Maximum entities indexed to keep per-frame scanning bounded on huge assemblies.
const MAX_ENTITIES: usize = 4096;

/// Kind of model entity or open document tab matched in an assistant reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    Occurrence,
    Body,
    Joint,
    Feature,
    Sketch,
    DocumentTab,
}

impl EntityKind {
    /// Short display label used in link hover tooltips.
    pub(crate) fn label(self) -> &'static str {
        match self {
            EntityKind::Occurrence => "Component",
            EntityKind::Body => "Body",
            EntityKind::Joint => "Joint",
            EntityKind::Feature => "Feature",
            EntityKind::Sketch => "Sketch",
            EntityKind::DocumentTab => "Open tab",
        }
    }
}

/// Target resolved when hovering or clicking an entity link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntityTarget {
    Occurrence { path: Vec<u64>, component: u64 },
    Body { name: String },
    Joint { id: u64 },
    Feature { id: u64 },
    Sketch { id: u64 },
    DocumentTab { tab: u64, index: usize },
}

/// A named entity link entry in the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntityRef {
    pub name: String,
    pub kind: EntityKind,
    pub target: EntityTarget,
}

/// Index of linkable entities in the active design and background document tabs.
#[derive(Clone, Debug, Default)]
pub(crate) struct EntityIndex {
    entries: Vec<EntityRef>,
    /// Exact name -> index in `entries` (for backticked inline code spans).
    exact: HashMap<String, usize>,
    /// First character -> indices into `entries` sorted longest-first (for prose matching).
    by_first_char: HashMap<char, Vec<usize>>,
}

impl EntityIndex {
    /// Build an index from raw entries, keeping the highest-priority target per exact name and
    /// ordering prose candidates longest-first.
    pub(crate) fn from_entries(raw: Vec<EntityRef>) -> Self {
        let mut sorted = raw;
        sorted.retain(|entry| {
            let trimmed = entry.name.trim();
            !trimmed.is_empty() && trimmed == entry.name && entry.name.chars().any(char::is_alphanumeric)
        });
        sorted.sort_by_erased(|a, b| {
            b.name
                .chars()
                .count()
                .cmp(&a.name.chars().count())
                .then_with(|| b.name.len().cmp(&a.name.len()))
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut entries: Vec<EntityRef> = Vec::with_capacity(sorted.len().min(MAX_ENTITIES));
        let mut exact: HashMap<String, usize> = HashMap::new();
        for entry in sorted {
            if exact.contains_key(&entry.name) {
                continue;
            }
            if entries.len() >= MAX_ENTITIES {
                break;
            }
            let idx = entries.len();
            exact.insert(entry.name.clone(), idx);
            entries.push(entry);
        }
        let mut by_first_char: HashMap<char, Vec<usize>> = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            if entry.name.chars().count() < MIN_PROSE_CHARS {
                continue;
            }
            if let Some(first) = entry.name.chars().next() {
                by_first_char.entry(first).or_default().push(idx);
            }
        }
        Self { entries, exact, by_first_char }
    }

    /// Build an index for the active design in `app`, with background open tabs as fallback.
    pub(crate) fn from_app(app: &SolveApp) -> Self {
        let doc = &app.session.doc;
        let world = crate::open_meshing::session_world(&app.session);
        let state = app.session.model.state();
        let mut raw = Vec::new();

        // 1. Occurrences & components (nested paths, occurrence labels, and component names).
        let occ_names: HashMap<u64, &str> = doc.occurrences.iter().map(|o| (o.id, o.name.as_str())).collect();
        for (component, path, _) in doc.placements() {
            if path.is_empty() {
                continue;
            }
            let Some(&leaf_id) = path.last() else { continue };
            let Some(&occ_name) = occ_names.get(&leaf_id) else { continue };
            let label = crate::dialogs_part_size::browser_label(app, component, occ_name);
            for name in [occ_name.to_owned(), label] {
                raw.push(EntityRef { name, kind: EntityKind::Occurrence, target: EntityTarget::Occurrence { path: path.clone(), component } });
            }
            if path.len() > 1 {
                let parts: Vec<&str> = path.iter().filter_map(|id| occ_names.get(id).copied()).collect();
                if parts.len() == path.len() {
                    for sep in [" / ", "/"] {
                        raw.push(EntityRef {
                            name: parts.join(sep),
                            kind: EntityKind::Occurrence,
                            target: EntityTarget::Occurrence { path: path.clone(), component },
                        });
                    }
                }
            }
        }
        for comp in &doc.components {
            let path = doc.first_path(comp.id);
            if !path.is_empty() && doc.placement_frame(&path).is_ok() {
                raw.push(EntityRef {
                    name: comp.name.clone(),
                    kind: EntityKind::Occurrence,
                    target: EntityTarget::Occurrence { path, component: comp.id },
                });
            }
        }

        // 2. Bodies (prefer placed world body names; fall back to evaluated state if unplaced).
        let bodies = if !world.bodies.is_empty() || state.bodies.is_empty() { &world.bodies } else { &state.bodies };
        for body in bodies {
            if !app.session.body_removed_later(&body.name) {
                raw.push(EntityRef { name: body.name.clone(), kind: EntityKind::Body, target: EntityTarget::Body { name: body.name.clone() } });
            }
        }

        // 3. Joints.
        for joint in &doc.assembly.joints {
            raw.push(EntityRef { name: joint.name.clone(), kind: EntityKind::Joint, target: EntityTarget::Joint { id: joint.id } });
        }

        // 4 & 5. Features and Sketches.
        for feature in &doc.features {
            let (kind, target) = if matches!(feature.kind, FeatureKind::Sketch { .. }) {
                (EntityKind::Sketch, EntityTarget::Sketch { id: feature.id })
            } else {
                (EntityKind::Feature, EntityTarget::Feature { id: feature.id })
            };
            raw.push(EntityRef { name: feature.name.clone(), kind, target });
        }

        // 6. Open document tabs (background tabs as fallback when no active-doc entity matches).
        let localized_untitled = solidcraft_ui_text::Locale::for_language(&app.preferences.language).text("ui.untitled");
        for index in 0..app.docs.count() {
            if index == app.docs.active {
                continue;
            }
            let Some(slot) = app.docs.slot(index) else { continue };
            if slot.session.path.is_none() && slot.session.doc.features.is_empty() && is_untitled_tab_name(&slot.session.doc.name, localized_untitled)
            {
                continue;
            }
            let tab = slot.tab;
            let title = crate::documents::tab_name(app, &slot.session);
            if !is_untitled_tab_name(&title, localized_untitled) {
                raw.push(EntityRef { name: title, kind: EntityKind::DocumentTab, target: EntityTarget::DocumentTab { tab, index } });
            }
            if !is_untitled_tab_name(&slot.session.doc.name, localized_untitled) {
                raw.push(EntityRef {
                    name: slot.session.doc.name.clone(),
                    kind: EntityKind::DocumentTab,
                    target: EntityTarget::DocumentTab { tab, index },
                });
            }
            if let Some(stem) = slot.session.path.as_deref().and_then(|p| std::path::Path::new(p).file_stem()) {
                let stem = stem.to_string_lossy().trim().to_string();
                if !stem.is_empty() && !is_untitled_tab_name(&stem, localized_untitled) {
                    raw.push(EntityRef { name: stem, kind: EntityKind::DocumentTab, target: EntityTarget::DocumentTab { tab, index } });
                }
            }
        }

        Self::from_entries(raw)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Exact match for backticked inline code (allows short names `< 3` chars).
    pub(crate) fn exact(&self, code: &str) -> Option<&EntityRef> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.exact.get(trimmed).and_then(|&idx| self.entries.get(idx))
    }

    /// Find non-overlapping entity matches in `text` as `(byte_start, byte_end, &EntityRef)`,
    /// longest-first with identifier/word-boundary checks and skipping `< 3`-char names.
    pub(crate) fn find_in_prose<'a>(&'a self, text: &str) -> Vec<(usize, usize, &'a EntityRef)> {
        if self.by_first_char.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut byte_idx = 0;
        let mut prev_ident = false;
        while byte_idx < text.len() {
            let rest = &text[byte_idx..];
            let Some(ch) = rest.chars().next() else { break };
            if !prev_ident && let Some(candidates) = self.by_first_char.get(&ch) {
                let mut matched = None;
                for &idx in candidates {
                    let entry = &self.entries[idx];
                    if rest.starts_with(&entry.name) {
                        let after = &rest[entry.name.len()..];
                        if !after.chars().next().is_some_and(is_ident_char) {
                            matched = Some((byte_idx, byte_idx + entry.name.len(), entry));
                            break;
                        }
                    }
                }
                if let Some((start, end, entry)) = matched {
                    out.push((start, end, entry));
                    prev_ident = entry.name.chars().next_back().is_some_and(is_ident_char);
                    byte_idx = end;
                    continue;
                }
            }
            prev_ident = is_ident_char(ch);
            byte_idx += ch.len_utf8();
        }
        out
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_untitled_tab_name(name: &str, localized_untitled: &str) -> bool {
    let trimmed = name.trim();
    trimmed.eq_ignore_ascii_case("untitled") || trimmed.eq_ignore_ascii_case(localized_untitled.trim())
}

#[derive(PartialEq, Eq)]
struct EntityIndexKey {
    /// Another design may have the addresses of a closed one.
    session: u64,
    doc_ptr: usize,
    world_ptr: usize,
    model_ptr: usize,
    active_tab: usize,
    tabs: Vec<(u64, String, usize)>,
}

/// Cached per-app [`EntityIndex`], rebuilt only when the active document, evaluated world, or open
/// tabs change.
#[derive(Default)]
pub(crate) struct EntityIndexCache {
    key: Option<EntityIndexKey>,
    index: Arc<EntityIndex>,
}

pub(crate) fn cached_index(app: &mut SolveApp) -> Arc<EntityIndex> {
    let world = crate::open_meshing::session_world(&app.session);
    let model = app.session.model.state();
    let tabs: Vec<(u64, String, usize)> = (0..app.docs.count())
        .filter(|&index| index != app.docs.active)
        .filter_map(|index| app.docs.slot(index))
        .map(|slot| (slot.tab, crate::documents::tab_name(app, &slot.session), Arc::as_ptr(&slot.session.doc) as usize))
        .collect();
    let key = EntityIndexKey {
        session: app.session.uid,
        doc_ptr: Arc::as_ptr(&app.session.doc) as usize,
        world_ptr: Arc::as_ptr(&world) as usize,
        model_ptr: Arc::as_ptr(&model) as usize,
        active_tab: app.docs.active,
        tabs,
    };
    if app.agent_chat.entity_index_cache.key.as_ref() == Some(&key) {
        return Arc::clone(&app.agent_chat.entity_index_cache.index);
    }
    let index = Arc::new(EntityIndex::from_app(app));
    app.agent_chat.entity_index_cache = EntityIndexCache { key: Some(key), index: Arc::clone(&index) };
    index
}

/// Viewport hover fields contributed by hovering an entity link in the assistant transcript, kept
/// apart so clearing them leaves Browser/Timeline hover intact.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LinkViewportHover {
    pub bodies: Vec<String>,
    pub feature: Option<u64>,
    pub joint: Option<u64>,
    pub plane: Option<String>,
}

/// Clear any viewport hover preview previously added by assistant entity links.
pub(crate) fn expire_hover(app: &mut SolveApp) -> bool {
    let prev = std::mem::take(&mut app.agent_chat.link_hover);
    let mut changed = !prev.bodies.is_empty() || prev.feature.is_some() || prev.joint.is_some() || prev.plane.is_some();
    for body in &prev.bodies {
        if let Some(pos) = app.viewport.hover_bodies.iter().position(|b| b == body) {
            app.viewport.hover_bodies.remove(pos);
        }
    }
    if let Some(feature) = prev.feature
        && app.viewport.hover_feature == Some(feature)
    {
        app.viewport.hover_feature = None;
    }
    if let Some(joint) = prev.joint
        && app.viewport.hover_joint == Some(joint)
    {
        app.viewport.hover_joint = None;
    }
    if let Some(plane) = prev.plane
        && app.viewport.hover_plane.as_ref() == Some(&plane)
    {
        app.viewport.hover_plane = None;
    }
    if !app.agent_chat.hover.is_empty() && matches!(app.agent_chat.hovered, None | Some(super::panel::Hovered::Entity(_))) {
        changed = true;
    }
    changed
}

/// Populate viewport preview highlight for a hovered entity link in the transcript.
pub(crate) fn apply_hover(app: &mut SolveApp, entity: &EntityRef) {
    match &entity.target {
        EntityTarget::Body { name } => {
            if !app.viewport.hover_bodies.contains(name) {
                app.viewport.hover_bodies.push(name.clone());
                app.agent_chat.link_hover.bodies.push(name.clone());
            }
        }
        EntityTarget::Occurrence { path, .. } => {
            for name in app.session.occurrence_bodies(path, true).unwrap_or_default() {
                if !app.viewport.hover_bodies.contains(&name) {
                    app.viewport.hover_bodies.push(name.clone());
                    app.agent_chat.link_hover.bodies.push(name);
                }
            }
        }
        EntityTarget::Feature { id } | EntityTarget::Sketch { id } => {
            if let Some(feature) = app.session.doc.feature(*id) {
                if feature.kind.is_construction() {
                    match solidcraft_engine::browser_find::construction_sel(feature) {
                        Sel::Plane { name, .. } => {
                            app.viewport.hover_plane = Some(name.clone());
                            app.agent_chat.link_hover.plane = Some(name);
                        }
                        sel => app.agent_chat.hover = vec![sel],
                    }
                } else {
                    app.viewport.hover_feature = Some(*id);
                    app.agent_chat.link_hover.feature = Some(*id);
                }
            }
        }
        EntityTarget::Joint { id } => {
            app.viewport.hover_joint = Some(*id);
            app.agent_chat.link_hover.joint = Some(*id);
        }
        EntityTarget::DocumentTab { .. } => {}
    }
}

/// Select, reveal in the Browser/Timeline, and frame the clicked entity in the 3D viewport.
pub(crate) fn navigate(app: &mut SolveApp, ctx: &egui::Context, entity: &EntityRef) {
    match &entity.target {
        EntityTarget::Body { name } => {
            app.tree.picked_joints.clear();
            let sel = Sel::Body { name: name.clone() };
            let _ = app.run("select.set", json!({ "items": [sel] }));
            crate::browser::reveal_body(app, name);
            if let Some(bounds) = crate::viewport::selection_bounds(app) {
                app.frame_bounds(bounds);
            }
        }
        EntityTarget::Occurrence { path, .. } => {
            app.tree.picked_joints.clear();
            let sel = Sel::Occurrence { path: path.clone() };
            let _ = app.run("select.set", json!({ "items": [sel] }));
            crate::browser::reveal_occurrence(app, path);
            if let Some(bounds) = crate::viewport::selection_bounds(app) {
                app.frame_bounds(bounds);
            }
        }
        EntityTarget::Joint { id } => {
            if app.tree.picked_joints != [*id] {
                crate::dialogs_assembly::pick_joint(app, *id, false);
            }
            crate::browser::reveal_joint(app, *id);
            if let Some(bounds) = joint_bounds(app, *id) {
                app.frame_bounds(bounds);
            }
        }
        EntityTarget::Sketch { id } => {
            app.tree.picked_joints.clear();
            let _ = app.run("select.set", json!({ "items": [Sel::Feature { id: *id }] }));
            crate::browser::reveal_sketch(app, *id);
            if !app.preferences.history_in_browser {
                crate::timeline_left::reveal_feature(app, *id);
                crate::browser::request_timeline_reveal(app, *id);
            }
            if let Some(bounds) = crate::viewport::selection_bounds(app) {
                app.frame_bounds(bounds);
            }
        }
        EntityTarget::Feature { id } => {
            app.tree.picked_joints.clear();
            if app.session.doc.feature(*id).is_some_and(|f| f.kind.is_construction()) {
                crate::browser::reveal_construction(app, *id);
            } else {
                let _ = app.run("select.set", json!({ "items": [Sel::Feature { id: *id }] }));
                if app.preferences.history_in_browser {
                    crate::browser::reveal_in_history(app, *id);
                } else {
                    let body = crate::open_meshing::session_world(&app.session).bodies.iter().find(|b| b.feature == *id).map(|b| b.name.clone());
                    if let Some(body) = body {
                        crate::browser::reveal_feature(app, *id, &body);
                    }
                    crate::timeline_left::reveal_feature(app, *id);
                    crate::browser::request_timeline_reveal(app, *id);
                }
            }
            if let Some(bounds) = crate::viewport::selection_bounds(app).or_else(|| crate::viewport::feature_bounds(app, *id)) {
                app.frame_bounds(bounds);
            }
        }
        EntityTarget::DocumentTab { tab, index } => {
            let target = app.docs.tab_index(*tab).unwrap_or(*index);
            crate::documents::switch(app, target);
        }
    }
    ctx.request_repaint();
}

fn joint_bounds(app: &SolveApp, id: u64) -> Option<Aabb3> {
    let (_, m) = crate::dialogs_assembly::joint_frames_world(&app.session).into_iter().find(|(jid, _)| *jid == id)?;
    let origin = apply_point(&m, Vec3::ZERO);
    let mut bounds = Aabb3::EMPTY;
    bounds.add(origin);
    Some(bounds.inflated(15.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body_ref(name: &str) -> EntityRef {
        EntityRef { name: name.into(), kind: EntityKind::Body, target: EntityTarget::Body { name: name.into() } }
    }

    fn occ_ref(name: &str, path: Vec<u64>) -> EntityRef {
        EntityRef { name: name.into(), kind: EntityKind::Occurrence, target: EntityTarget::Occurrence { path, component: 1 } }
    }

    #[test]
    fn longest_match_and_word_boundaries_skip_short_prose_words() {
        let index = EntityIndex::from_entries(vec![
            body_ref("Bracket"),
            body_ref("Bracket Assembly"),
            body_ref("A1"),
            occ_ref("Cartridge", vec![1]),
            occ_ref("Cartridge:1", vec![1]),
        ]);

        // Longest-first precedence: "Bracket Assembly" wins over "Bracket",
        // and "Cartridge:1" wins over "Cartridge".
        let prose = "Check Bracket Assembly, Cartridge:1, and Bracket in Bracket_2 or BracketArm; also A1.";
        let hits: Vec<(&str, &str)> = index.find_in_prose(prose).into_iter().map(|(s, e, r)| (&prose[s..e], r.name.as_str())).collect();
        assert_eq!(
            hits,
            vec![("Bracket Assembly", "Bracket Assembly"), ("Cartridge:1", "Cartridge:1"), ("Bracket", "Bracket"),],
            "short <3-char names and identifier substrings must not match in prose"
        );

        // Inside backticked inline code, exact matching includes short names (< 3 chars).
        assert_eq!(index.exact("A1").map(|e| e.name.as_str()), Some("A1"));
        assert_eq!(index.exact(" A1 ").map(|e| e.name.as_str()), Some("A1"));
        assert!(index.exact("Bracket_2").is_none());
    }

    #[test]
    fn priority_order_prefers_occurrence_then_body_then_joint_then_feature_then_sketch_then_tab() {
        let index = EntityIndex::from_entries(vec![
            EntityRef { name: "Shared".into(), kind: EntityKind::DocumentTab, target: EntityTarget::DocumentTab { tab: 9, index: 1 } },
            EntityRef { name: "Shared".into(), kind: EntityKind::Sketch, target: EntityTarget::Sketch { id: 5 } },
            EntityRef { name: "Shared".into(), kind: EntityKind::Feature, target: EntityTarget::Feature { id: 4 } },
            EntityRef { name: "Shared".into(), kind: EntityKind::Joint, target: EntityTarget::Joint { id: 3 } },
            EntityRef { name: "Shared".into(), kind: EntityKind::Body, target: EntityTarget::Body { name: "Shared".into() } },
            EntityRef { name: "Shared".into(), kind: EntityKind::Occurrence, target: EntityTarget::Occurrence { path: vec![1], component: 2 } },
            EntityRef { name: "OtherDoc".into(), kind: EntityKind::DocumentTab, target: EntityTarget::DocumentTab { tab: 10, index: 2 } },
        ]);
        assert_eq!(index.exact("Shared").map(|e| e.kind), Some(EntityKind::Occurrence));
        assert_eq!(index.exact("OtherDoc").map(|e| e.kind), Some(EntityKind::DocumentTab));
    }
}
