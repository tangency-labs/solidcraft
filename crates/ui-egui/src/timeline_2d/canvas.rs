//! 2D Grid Canvas, Two-Tier Header, Pinned Component Tracks, and Marker Scrubber.

use super::deps::DependencyGraph;
use super::state::Timeline2DState;
use crate::SolveApp;
use crate::ui_kit::Menu;
use egui::{FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use solidcraft_engine::Session;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Document, Feature, FeatureKind, Model, ModelBody, ModelState};
use solidcraft_engine::geom::Vec3Geom;
use solidcraft_theme::Tokens;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub const HEADER_BANNER_HEIGHT: f32 = 26.0;
pub const HEADER_T1_HEIGHT: f32 = 22.0;
pub const HEADER_T2_HEIGHT: f32 = 20.0;
pub const HEADER_TOTAL_HEIGHT: f32 = HEADER_BANNER_HEIGHT + HEADER_T1_HEIGHT + HEADER_T2_HEIGHT;
pub const ROW_HEIGHT: f32 = 38.0;
pub const COL_WIDTH: f32 = 52.0;
pub const PINNED_LEFT_WIDTH: f32 = 160.0;
pub const CHIP_WIDTH: f32 = 38.0;
pub const CHIP_HEIGHT: f32 = 32.0;
pub const SCROLLBAR_RESERVE_HEIGHT: f32 = 10.0;
/// Two rows at least: a short resize keeps the 2D view and never leaves a lone row.
pub const MIN_DOCK_HEIGHT: f32 = HEADER_TOTAL_HEIGHT + 2.0 * ROW_HEIGHT + SCROLLBAR_RESERVE_HEIGHT;
pub const DOCK_TOTAL_HEIGHT: f32 = HEADER_TOTAL_HEIGHT + 4.0 * ROW_HEIGHT + SCROLLBAR_RESERVE_HEIGHT;
pub const VIRTUAL_GROUP_HEIGHT: f32 = DOCK_TOTAL_HEIGHT;

/// Discovers component IDs and names for the 2D timeline tracks.
pub fn discover_component_tracks(app: &SolveApp) -> (Vec<u64>, BTreeMap<u64, String>) {
    let mut tracks = ComponentTracks::new(&app.session);
    let final_state = app.session.model.state();
    for index in 0..app.session.doc.features.len() {
        tracks.check(&app.session, &final_state, index);
    }
    tracks.rows(&app.session.doc)
}

struct ComponentTracks {
    /// Indices into this revision's evaluated results, without keeping body snapshots alive.
    states: HashMap<u64, (Option<usize>, usize)>,
    first_use: BTreeMap<u64, usize>,
    affected: Vec<Option<Vec<u64>>>,
    next: usize,
}

impl ComponentTracks {
    fn new(session: &Session) -> Self {
        // The state before a result is the last one that was not skipped (Model::state_before).
        let mut states = HashMap::with_capacity(session.model.results.len());
        let mut before = None;
        for (i, result) in session.model.results.iter().enumerate() {
            states.entry(result.id).or_insert((before, i));
            if !result.skipped {
                before = Some(i);
            }
        }
        Self { states, first_use: BTreeMap::new(), affected: vec![None; session.doc.features.len()], next: 0 }
    }

    fn check(&mut self, session: &Session, final_state: &ModelState, i: usize) {
        if self.affected[i].is_some() {
            return;
        }
        let f = &session.doc.features[i];
        let results = &session.model.results;
        let before_state = self.states.get(&f.id).and_then(|&(before, _)| before.map(|b| results[b].state.as_ref()));
        let states = self
            .states
            .get(&f.id)
            .map(|&(before, after)| (before.map_or(&[][..], |b| results[b].state.bodies.as_slice()), results[after].state.bodies.as_slice()));
        let affected = affected_components(&session.doc, f, states, before_state, Some(final_state));
        for &cid in &affected {
            let first = self.first_use.entry(cid).or_insert(i);
            *first = (*first).min(i);
        }
        self.affected[i] = Some(affected);
    }

    fn prepare(&mut self, session: &Session, graph: &DependencyGraph, visible: &[VisualColumn], ctx: &egui::Context) {
        if self.next == self.affected.len() {
            return;
        }
        let final_state = session.model.state();
        for col in visible {
            if let VisualColumn::Features { features, .. } = col {
                for id in features {
                    if let Some(&i) = graph.id_to_index.get(id) {
                        self.check(session, &final_state, i);
                    }
                }
            }
        }
        // Hidden steps can introduce undeclared rows. Discover them between paints, leaving
        // time for input instead of walking a large assembly's entire history on the first frame.
        let began = web_time::Instant::now();
        let end = (self.next + visible.len().max(1)).min(self.affected.len());
        while self.next < end {
            self.check(session, &final_state, self.next);
            self.next += 1;
            if began.elapsed() >= std::time::Duration::from_millis(2) {
                break;
            }
        }
        if self.next < self.affected.len() {
            ctx.request_repaint();
        }
    }

    fn rows(&self, doc: &Document) -> (Vec<u64>, BTreeMap<u64, String>) {
        let (mut ids, mut names) = super::assembly::collect_component_ids_and_names(doc);
        // An old design can reference an undeclared row. Keep first-use order even when a
        // later column was visited first. A feature's affected IDs are in ascending order.
        let mut extra: Vec<_> = self.first_use.iter().filter(|(id, _)| !names.contains_key(id)).map(|(&id, &i)| (i, id)).collect();
        extra.sort_unstable();
        for (_, id) in extra {
            ids.push(id);
            names.insert(id, format!("Component {id}"));
        }
        (ids, names)
    }
}

/// The parts of the grid that depend only on the design. A single slot per window keeps
/// closed designs out of memory and lets scrolling and selection reuse the same analysis.
struct TimelineAnalysis {
    key: (u64, u64),
    tracks: Mutex<ComponentTracks>,
    graph: DependencyGraph,
}

impl TimelineAnalysis {
    fn get(ctx: &egui::Context, session: &Session) -> Arc<Self> {
        let id = egui::Id::unique("timeline_2d_analysis");
        let key = (session.uid, session.model_revision());
        if let Some(cached) = ctx.data(|d| d.get_temp::<Arc<Self>>(id))
            && cached.key == key
        {
            return cached;
        }
        let data = Arc::new(Self { key, tracks: Mutex::new(ComponentTracks::new(session)), graph: DependencyGraph::from_doc(&session.doc) });
        ctx.data_mut(|d| d.insert_temp(id, data.clone()));
        data
    }
}

/// Represents a visual column on the timeline grid.
#[derive(Clone, Debug)]
pub enum VisualColumn {
    /// A single feature column (or multiple features in multi-component step).
    Features { step_number: usize, features: Vec<u64>, open_group: Option<ObjectId> },
    /// A folded group column collapsing member features into a single virtual chip.
    FoldedGroup { group_id: ObjectId, features: Vec<u64> },
}

impl VisualColumn {
    /// Returns true if this visual column represents a folded group.
    pub fn is_folded_group(&self) -> bool {
        matches!(self, VisualColumn::FoldedGroup { .. })
    }

    /// Returns the slice of feature IDs contained in this visual column.
    pub fn feature_ids(&self) -> &[u64] {
        match self {
            VisualColumn::Features { features, .. } => features,
            VisualColumn::FoldedGroup { features, .. } => features,
        }
    }
}

/// Renders the 2D Timeline dock contents.
pub fn paint_timeline_2d(app: &mut SolveApp, ui: &mut Ui, floating: bool) {
    let t = Tokens::get();
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    let total_rect = ui.max_rect();
    let painter = ui.painter().clone();

    // Load or initialize state
    let mut state = Timeline2DState::load_scoped(ui.ctx(), Some(app.session.uid));

    // The session selection is the source of truth, as in the 1D timeline: Delete, the 3D view
    // and agents act on it. A change made below goes back to it at the end of the frame.
    state.selected_features = crate::timeline::selected_feature_ids(app).into_iter().collect();
    // Joints the same way: the browser's joint pick, which Delete and the joint panels read.
    state.selected_joints = app.tree.picked_joints.iter().copied().collect();
    let selection_before = state.selected_features.clone();
    let mut keep_other_selection = false;
    let mut clicked_chip: Option<(u64, egui::Modifiers)> = None;
    if app.deferred.is_none() {
        state.separately_suppressed_features.retain(|id| app.session.doc.feature(*id).is_some_and(|f| f.suppressed));
    }
    if app.session.doc.features.is_empty() {
        state.selected_features.clear();
        state.folded_groups.clear();
        state.separately_suppressed_features.clear();
    }

    let analysis = TimelineAnalysis::get(ui.ctx(), &app.session);
    let dep_graph = &analysis.graph;
    let total_features = app.session.doc.features.len();
    let marker_slot = app.session.doc.marker.unwrap_or(total_features);

    // 3. Build visual columns (respecting folded groups)
    let visual_columns = build_visual_columns(&app.session.doc, &state.folded_groups);
    let num_columns = visual_columns.len();

    // The selected feature's corridor, checked move by move beside the window (one feature only:
    // several move as a block, which the graph's corridor still bounds).
    let now = ui.input(|i| i.time);
    let checks = super::corridor_check::Checks::of(ui.ctx(), &app.session);
    let mut checks = checks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let single = if state.selected_features.len() == 1 { state.focused_feature() } else { None };
    let checking = single.and_then(|id| dep_graph.corridor_for(id).map(|c| (id, (c.min_slot, c.max_slot), c.current_slot)));
    checks.follow(&app.session, checking, now, ui.ctx());
    let shown = single.and_then(|id| checks.shown(id, now));
    if checks.animating(now) {
        ui.ctx().request_repaint();
    }
    // Only the two ends of a checked corridor need their columns. Folded steps share a column.
    let step_col = |step: f32| -> Option<f32> {
        let column = |i| feature_to_visual_col(&visual_columns, *dep_graph.features.get(i)?).map(|c| c as f32);
        let (a, b) = (step.floor().max(0.0) as usize, step.ceil().max(0.0) as usize);
        let (ca, cb) = (column(a)?, column(b)?);
        Some(ca + (cb - ca) * (step - a as f32))
    };
    // The checked corridor of the feature being dragged, in visual columns.
    let dragged_checked = match state.drag {
        Some(super::state::DragTarget::Feature { id, .. }) => {
            checks.corridor(id).and_then(|(low, high)| Some((step_col(low as f32)? as usize, step_col(high as f32)? as usize)))
        }
        _ => None,
    };
    drop(checks);

    // Map marker feature slot to its visual column boundary
    let marker_visual_col = if let Some(marker_idx) = app.session.doc.marker {
        if marker_idx < total_features {
            let f = &app.session.doc.features[marker_idx];
            feature_to_visual_col(&visual_columns, f.id).unwrap_or(num_columns)
        } else {
            num_columns
        }
    } else {
        num_columns
    };

    let has_assembly_section = true;
    let num_joints = app.session.doc.assembly.joints.len();

    // 4. Compute layout dimensions and split sections
    let grid_origin_x = total_rect.left() + PINNED_LEFT_WIDTH;
    let available_track_space = (total_rect.width() - PINNED_LEFT_WIDTH).max(0.0);

    let (modeling_rect, splitter_rect, assembly_rect, strip_modeling_rect, strip_assembly_rect, full_track_space) = if has_assembly_section {
        let full_track_space = (available_track_space - super::assembly::DOCK_STRIP_WIDTH - super::assembly::SPLITTER_WIDTH).max(400.0);
        let split_content_w = (available_track_space - super::assembly::SPLITTER_WIDTH).max(100.0);

        if state.is_modeling_collapsed {
            let s_m = Rect::from_min_size(pos2(grid_origin_x, total_rect.top()), vec2(super::assembly::DOCK_STRIP_WIDTH, total_rect.height()));
            let sp = Rect::from_min_size(
                pos2(grid_origin_x + super::assembly::DOCK_STRIP_WIDTH, total_rect.top()),
                vec2(super::assembly::SPLITTER_WIDTH, total_rect.height()),
            );
            let asm = Rect::from_min_max(
                pos2(grid_origin_x + super::assembly::DOCK_STRIP_WIDTH + super::assembly::SPLITTER_WIDTH, total_rect.top()),
                total_rect.right_bottom(),
            );
            (None, Some(sp), Some(asm), Some(s_m), None, full_track_space)
        } else if state.is_assembly_collapsed {
            let s_a = Rect::from_min_size(
                pos2(total_rect.right() - super::assembly::DOCK_STRIP_WIDTH, total_rect.top()),
                vec2(super::assembly::DOCK_STRIP_WIDTH, total_rect.height()),
            );
            let sp = Rect::from_min_size(
                pos2(total_rect.right() - super::assembly::DOCK_STRIP_WIDTH - super::assembly::SPLITTER_WIDTH, total_rect.top()),
                vec2(super::assembly::SPLITTER_WIDTH, total_rect.height()),
            );
            let m = Rect::from_min_max(
                pos2(grid_origin_x, total_rect.top()),
                pos2(total_rect.right() - super::assembly::DOCK_STRIP_WIDTH - super::assembly::SPLITTER_WIDTH, total_rect.bottom()),
            );
            (Some(m), Some(sp), None, None, Some(s_a), full_track_space)
        } else {
            let target_m_w = (split_content_w * state.modeling_split_ratio)
                .clamp(super::assembly::SNAP_THRESHOLD, split_content_w - super::assembly::SNAP_THRESHOLD);
            let m = Rect::from_min_size(pos2(grid_origin_x, total_rect.top()), vec2(target_m_w, total_rect.height()));
            let sp =
                Rect::from_min_size(pos2(grid_origin_x + target_m_w, total_rect.top()), vec2(super::assembly::SPLITTER_WIDTH, total_rect.height()));
            let asm =
                Rect::from_min_max(pos2(grid_origin_x + target_m_w + super::assembly::SPLITTER_WIDTH, total_rect.top()), total_rect.right_bottom());
            (Some(m), Some(sp), Some(asm), None, None, full_track_space)
        }
    } else {
        let m = Rect::from_min_max(pos2(grid_origin_x, total_rect.top()), total_rect.right_bottom());
        (Some(m), None, None, None, None, available_track_space)
    };

    let whole_cols = (full_track_space / COL_WIDTH).floor() as usize;
    let fractional_width = full_track_space - (whole_cols as f32 * COL_WIDTH);

    let (modeling_grid_cols, modeling_content_width) =
        if num_columns + 3 > whole_cols { (num_columns + 3, (num_columns + 3) as f32 * COL_WIDTH) } else { (whole_cols, full_track_space) };

    let (assembly_grid_cols, assembly_content_width) =
        if num_joints + 3 > whole_cols { (num_joints + 3, (num_joints + 3) as f32 * COL_WIDTH) } else { (whole_cols, full_track_space) };

    let m_max_scroll_x = modeling_rect.map(|r| (modeling_content_width - r.width()).max(0.0)).unwrap_or(0.0);
    state.scroll_x = state.scroll_x.clamp(0.0, m_max_scroll_x);

    let a_max_scroll_x = assembly_rect.map(|r| (assembly_content_width - r.width()).max(0.0)).unwrap_or(0.0);
    state.assembly_scroll_x = state.assembly_scroll_x.clamp(0.0, a_max_scroll_x);

    // 5. Handle mouse wheel scrolling and rubberband overscroll
    // A mouse wheel reports lines and a touchpad points: both pan by points, as egui's scroll
    // areas do.
    let line_speed = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    let (scroll_delta, wheel_scroll_y) = ui.input(|i| {
        i.events.iter().fold((egui::Vec2::ZERO, false), |(sum, wheel), e| match e {
            egui::Event::MouseWheel { unit, delta, source, .. } => {
                let points = match unit {
                    egui::MouseWheelUnit::Point => *delta,
                    egui::MouseWheelUnit::Line => *delta * line_speed,
                    egui::MouseWheelUnit::Page => *delta * total_rect.height(),
                };
                let discrete = super::state::discrete_wheel(*unit, *source);
                (sum + points, wheel || (discrete && delta.y != 0.0))
            }
            _ => (sum, wheel),
        })
    });
    let pointer_in_asm = ui.input(|i| i.pointer.hover_pos().is_some_and(|pos| assembly_rect.is_some_and(|r| r.contains(pos))));

    let over_timeline = ui.rect_contains_pointer(total_rect);
    let shift = ui.input(|i| i.modifiers.shift);
    let pan = over_timeline && ui.input(|i| i.pointer.button_down(egui::PointerButton::Middle));
    let drag_delta = ui.input(|i| i.pointer.delta());
    if over_timeline {
        let mut scroll = |delta: f32| {
            if pointer_in_asm {
                state.assembly_scroll_x = (state.assembly_scroll_x - delta).clamp(0.0, a_max_scroll_x);
            } else {
                state.scroll_x = (state.scroll_x - delta).clamp(0.0, m_max_scroll_x);
            }
        };
        scroll(scroll_delta.x);
        if shift {
            scroll(scroll_delta.y);
        }
        if pan {
            scroll(drag_delta.x);
        }
    }

    let grid_rect = modeling_rect.map_or(Rect::NOTHING, |r| Rect::from_min_max(pos2(grid_origin_x, r.top() + HEADER_TOTAL_HEIGHT), r.right_bottom()));
    // Read the pan before choosing columns so a long drag shows the correct chips in this frame.
    let background_pan = modeling_rect.and_then(|_| {
        let response = ui.interact(grid_rect, ui.scope_id().with("modeling_bg_pan"), Sense::drag());
        let marker_dragged = ["marker_head_2d", "marker_line_2d"].iter().any(|id| ui.ctx().is_being_dragged(ui.scope_id().with(id)));
        (response.dragged() && state.drag.is_none() && !marker_dragged).then(|| response.drag_delta())
    });
    if let Some(delta) = background_pan {
        state.scroll_x = (state.scroll_x - delta.x).clamp(0.0, m_max_scroll_x);
    }
    let visible = modeling_rect.filter(|r| r.width() > 0.0).map_or(&[][..], |rect| {
        let first = ((state.scroll_x / COL_WIDTH).ceil() as usize).saturating_sub(1).min(num_columns);
        let end = (((state.scroll_x + rect.width()) / COL_WIDTH) as usize + 1).min(num_columns);
        visual_columns.get(first..end).unwrap_or_default()
    });
    let mut tracks = analysis.tracks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    tracks.prepare(&app.session, dep_graph, visible, ui.ctx());
    let (component_ids, component_names) = tracks.rows(&app.session.doc);
    let affected = |id: &u64| tracks.affected.get(*dep_graph.id_to_index.get(id)?)?.as_deref();
    let visual_joints = super::assembly::build_visual_joints(&app.session.doc, &component_ids, &component_names);
    let num_tracks = component_ids.len();
    let content_height = HEADER_TOTAL_HEIGHT + num_tracks as f32 * ROW_HEIGHT + SCROLLBAR_RESERVE_HEIGHT;
    let max_scroll_y = (content_height - total_rect.height()).max(0.0);
    state.scroll_y = state.scroll_y.clamp(0.0, max_scroll_y);
    if over_timeline && !shift && scroll_delta.y != 0.0 {
        state.scroll_wheel_y(scroll_delta.y, max_scroll_y, wheel_scroll_y);
    } else {
        // Decay any continuous-input overscroll even when the pointer leaves
        // the panel or Shift turns the wheel into horizontal scrolling.
        state.overscroll_y *= 0.85;
    }

    // 5b. Middle-button grab-and-drag pan gesture across entire timeline
    if pan {
        state.scroll_y = (state.scroll_y - drag_delta.y).clamp(0.0, max_scroll_y);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        ui.ctx().request_repaint();
    }

    // 6. Draw Orthogonal CAD Background Grid for Geometric Modeling
    let active_comp_id = app.session.active_component;
    let active_track_idx = component_ids.iter().position(|&cid| cid == active_comp_id);
    let grid_right = modeling_rect.map(|r| r.right()).unwrap_or(grid_origin_x);
    let m_is_open = modeling_rect.is_some();

    let grid_painter = ui.painter().with_clip_rect(grid_rect);
    let grid_line_color = t.border.gamma_multiply(0.25);

    if m_is_open {
        // Background grab-and-drag pan gesture on empty modeling grid
        if let Some(delta) = background_pan {
            state.scroll_y = (state.scroll_y - delta.y).clamp(0.0, max_scroll_y);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
        }

        // Subtle background wash on the active component track row
        if let Some(idx) = active_track_idx {
            let ry = total_rect.top() + HEADER_TOTAL_HEIGHT + idx as f32 * ROW_HEIGHT - state.scroll_y + state.overscroll_y;
            let active_track_rect = Rect::from_min_size(pos2(grid_origin_x, ry), vec2((grid_right - grid_origin_x).max(0.0), ROW_HEIGHT));
            let visible_active_rect = active_track_rect.intersect(grid_rect);
            if visible_active_rect.is_positive() {
                grid_painter.rect_filled(visible_active_rect, 0.0, accent.color.gamma_multiply(0.045));
            }
        }

        for r in 0..=num_tracks {
            let y = total_rect.top() + HEADER_TOTAL_HEIGHT + r as f32 * ROW_HEIGHT - state.scroll_y + state.overscroll_y;
            if y >= grid_rect.top() && y <= grid_rect.bottom() {
                let line_stroke = if active_track_idx.is_some_and(|idx| r == idx || r == idx + 1) {
                    Stroke::new(1.0, accent.color.gamma_multiply(0.20))
                } else {
                    Stroke::new(1.0, grid_line_color)
                };
                grid_painter.line_segment([pos2(grid_origin_x, y), pos2(grid_right, y)], line_stroke);
            }
        }
        for c in 0..=modeling_grid_cols {
            let x = grid_origin_x + c as f32 * COL_WIDTH - state.scroll_x;
            if x >= grid_origin_x && x <= grid_right {
                grid_painter.line_segment([pos2(x, grid_rect.top()), pos2(x, grid_rect.bottom())], Stroke::new(1.0, grid_line_color));
            }
        }

        // 6b. Draw subtle cell alignment dots (·) in unoccupied whole cells across the grid (NO DOT on half-column).
        // While the selected feature's corridor is checked, a light runs along them towards it.
        let lighting = shown.is_some_and(|s| s.light_low.is_some() || s.light_high.is_some());
        if app.preferences.timeline_2d_cell_dots || lighting {
            let opacity = super::DOT_OPACITY;
            let active_dot_color = accent.color.gamma_multiply(opacity * 0.9);
            let regular_dot_color = t.text_dim.gamma_multiply(opacity * 0.7);
            let inactive_dot_color = t.border.gamma_multiply(opacity * 0.5);

            for c in 0..whole_cols {
                let col_x = grid_origin_x + c as f32 * COL_WIDTH - state.scroll_x;
                if col_x + COL_WIDTH < grid_origin_x || col_x > grid_right {
                    continue;
                }
                let cx = col_x + COL_WIDTH / 2.0;
                let is_active = c < marker_visual_col;
                let light = shown
                    .zip(visual_columns.get(c).and_then(|col| col.feature_ids().first()).and_then(|id| app.session.doc.feature_index(*id)))
                    .map_or(0.0, |(s, step)| s.light_at(step));
                if light <= 0.0 && !app.preferences.timeline_2d_cell_dots {
                    continue;
                }

                let occupied = visual_columns.get(c).and_then(|col| occupied_rows(col, affected, &component_ids));
                for t_idx in 0..num_tracks {
                    if occupied.as_ref().is_some_and(|rows| rows.contains(&t_idx)) {
                        continue;
                    }
                    let cy =
                        total_rect.top() + HEADER_TOTAL_HEIGHT + t_idx as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0 - state.scroll_y + state.overscroll_y;
                    if cy >= grid_rect.top() - 2.0 && cy <= grid_rect.bottom() + 2.0 {
                        let dot_color = if Some(t_idx) == active_track_idx {
                            active_dot_color
                        } else if is_active {
                            regular_dot_color
                        } else {
                            inactive_dot_color
                        };
                        let dot_color = if light > 0.0 { dot_color.lerp_to_gamma(t.form_success, light) } else { dot_color };
                        grid_painter.circle_filled(pos2(cx, cy), 1.75 + light, dot_color);
                    }
                }
            }
        }
    }

    // 7. Calculate Active Selection and Movable Corridor in Visual Columns
    let selected_id = state.focused_feature();
    // Checked (or being checked) for one feature: where its brackets are now, moving in as the
    // checks come back; otherwise the graph's corridor.
    let visual_corridor: Option<(f32, f32)> = shown
        .and_then(|s| Some((step_col(s.low)?, step_col(s.high)?)))
        .or_else(|| compute_visual_corridor(&visual_columns, dep_graph, &state.selected_features).map(|(a, b)| (a as f32, b as f32)));

    // Draw movable corridor background tint if selected (brackets painted in Step 11b on top of tracks and marker)
    if let Some((min_col, max_col)) = visual_corridor {
        let tracks_height = num_tracks.max(1) as f32 * ROW_HEIGHT;
        let content_tracks_top = grid_rect.top() - state.scroll_y + state.overscroll_y;
        let content_tracks_bottom = content_tracks_top + tracks_height;

        let corridor_top = content_tracks_top.max(grid_rect.top());
        let corridor_bottom = content_tracks_bottom.min(grid_rect.bottom());

        paint_movable_corridor_background(
            &grid_painter,
            grid_origin_x,
            state.scroll_x,
            corridor_top,
            corridor_bottom,
            min_col,
            max_col,
            marker_visual_col,
            &t,
        );
    }

    // 8. Paint Multi-Component Dotted Connectors & Action Chips
    let mut action_to_edit: Option<u64> = None;
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    // The suppressed features as the design has them now; rebuilt after a chip's command runs.
    let mut suppressed_ids = DependencyGraph::suppressed_ids(&app.session.doc);

    for (col_idx, col) in visual_columns.iter().enumerate() {
        if !m_is_open {
            break;
        }
        let col_x = grid_origin_x + col_idx as f32 * COL_WIDTH - state.scroll_x;
        if col_x + COL_WIDTH < grid_origin_x || col_x > grid_right {
            continue;
        }

        match col {
            VisualColumn::Features { features, open_group, .. } => {
                // If open group, draw subtle corridor tint in Tier 2
                if let Some(_grp_id) = open_group {
                    let banner_rect = Rect::from_min_size(
                        pos2(col_x, total_rect.top() + HEADER_BANNER_HEIGHT + HEADER_T1_HEIGHT),
                        vec2(COL_WIDTH, HEADER_T2_HEIGHT),
                    );
                    let tint = t.accent.gamma_multiply(0.06);
                    painter.rect_filled(banner_rect, 0.0, tint);
                }

                let is_active = col_idx < marker_visual_col;

                // Collect all chips to paint for this column: (fid, track_idx)
                let mut column_chips: Vec<(u64, usize)> = Vec::new();
                let mut all_track_indices: Vec<usize> = Vec::new();
                let mut any_selected = false;

                for &fid in features {
                    if let Some(f) = app.session.doc.feature(fid) {
                        let affected = affected(&fid).unwrap_or(std::slice::from_ref(&f.component));
                        let mut tracks: Vec<usize> = affected.iter().filter_map(|cid| component_ids.iter().position(|id| id == cid)).collect();
                        if tracks.is_empty() {
                            let default_track = component_ids.iter().position(|&cid| cid == f.component).unwrap_or(0);
                            tracks.push(default_track);
                        }
                        tracks.sort_unstable();
                        tracks.dedup();

                        if state.is_selected(fid) {
                            any_selected = true;
                        }

                        for &t_idx in &tracks {
                            column_chips.push((fid, t_idx));
                            all_track_indices.push(t_idx);
                        }
                    }
                }

                all_track_indices.sort_unstable();
                all_track_indices.dedup();

                // If multi-component (or multiple actions across tracks), draw dead-centered vertical dotted connector
                if all_track_indices.len() > 1
                    && let (Some(&min_track), Some(&max_track)) = (all_track_indices.first(), all_track_indices.last())
                {
                    let y1 = total_rect.top() + HEADER_TOTAL_HEIGHT + min_track as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0 - state.scroll_y
                        + state.overscroll_y;
                    let y2 = total_rect.top() + HEADER_TOTAL_HEIGHT + max_track as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0 - state.scroll_y
                        + state.overscroll_y;

                    if y1 < y2 && y1 < grid_rect.bottom() && y2 > grid_rect.top() {
                        let cx = col_x + COL_WIDTH / 2.0;
                        let line_color = if any_selected {
                            if is_active { accent.color } else { t.text_dim }
                        } else {
                            if is_active { t.text_dim } else { t.border.gamma_multiply(0.7) }
                        };
                        let dot_radius = if any_selected { 1.5 } else { 1.25 };
                        paint_dotted_vertical_line(&grid_painter, cx, y1, y2, line_color, dot_radius);
                    }
                }

                let prereq_col = t.warning;
                let dep_col = t.accent;

                // Paint individual chips
                for (fid, track_idx) in column_chips {
                    if let Some(f) = app.session.doc.feature(fid) {
                        let chip_top = total_rect.top() + HEADER_TOTAL_HEIGHT + track_idx as f32 * ROW_HEIGHT + (ROW_HEIGHT - CHIP_HEIGHT) / 2.0
                            - state.scroll_y
                            + state.overscroll_y;
                        let chip_rect = Rect::from_min_size(pos2(col_x + (COL_WIDTH - CHIP_WIDTH) / 2.0, chip_top), vec2(CHIP_WIDTH, CHIP_HEIGHT));

                        if chip_rect.bottom() < grid_rect.top() || chip_rect.top() > grid_rect.bottom() {
                            continue;
                        }

                        let is_active = col_idx < marker_visual_col;
                        let is_selected = state.is_selected(fid);
                        let is_prereq = selected_id.is_some_and(|sel| dep_graph.is_prerequisite(sel, fid));
                        let is_dependent = selected_id.is_some_and(|sel| dep_graph.is_dependent(sel, fid));

                        let resp = ui.interact(chip_rect, ui.scope_id().with(("chip_2d", fid, track_idx)), Sense::click_and_drag());
                        crate::scenario::publish_handle(&format!("timeline_2d:{}", f.name), chip_rect.center());
                        if resp.hovered() {
                            state.hovered_feature = Some(fid);
                        }

                        if resp.drag_started() {
                            state.drag = Some(super::state::DragTarget::Feature {
                                id: fid,
                                start_col: col_idx,
                                track_idx,
                                current_pos: pointer_pos.unwrap_or(chip_rect.center()),
                            });
                            if !state.is_selected(fid) {
                                state.select_single(fid);
                            }
                        }

                        let is_suppressed = dep_graph.is_suppressed_in(&suppressed_ids, fid);

                        // Attach rich hover tooltip showing action name, kind, status
                        let resp = if state.drag.is_none() {
                            let res = app.session.model.result(fid);
                            let inactive = (!is_active).then(|| col_idx.saturating_sub(marker_visual_col) + 1);
                            resp.on_hover_text(chip_tooltip(&f.name, f.kind.type_name(), res, is_suppressed, inactive))
                        } else {
                            resp
                        };

                        // Selection clicks are handled after the chips are drawn: an open dialog may
                        // take the feature first, as in the 1D timeline.
                        if resp.clicked() {
                            clicked_chip = Some((fid, ui.input(|i| i.modifiers)));
                        }

                        if resp.double_clicked() {
                            action_to_edit = Some(fid);
                        }

                        let is_being_dragged = matches!(state.drag, Some(super::state::DragTarget::Feature { id, .. }) if id == fid);

                        if is_being_dragged {
                            grid_painter.rect_filled(chip_rect, egui::CornerRadius::same(t.radius_sm), t.timeline.gamma_multiply(0.35));
                            grid_painter.rect_stroke(
                                chip_rect,
                                egui::CornerRadius::same(t.radius_sm),
                                Stroke::new(1.0, t.border.gamma_multiply(0.4)),
                                StrokeKind::Inside,
                            );
                        } else {
                            // Paint action chip
                            paint_action_chip(
                                &grid_painter,
                                chip_rect,
                                f,
                                crate::timeline::feature_status(app, fid),
                                is_active,
                                is_selected,
                                is_prereq,
                                is_dependent,
                                is_suppressed,
                                prereq_col,
                                dep_col,
                                accent,
                                &t,
                            );
                        }

                        // A right-click outside the selection selects that chip first, in the same
                        // frame, so the menu below is built for it alone.
                        if resp.secondary_clicked() {
                            state.select_for_context_menu(fid);
                        }

                        // Attach context menu
                        if state.drag.is_none() && Menu::context_active(&resp) {
                            let targets = if state.selected_features.contains(&fid) {
                                state.selected_features.iter().copied().collect::<Vec<_>>()
                            } else {
                                vec![fid]
                            };
                            let sel_count = state.selected_features.len();
                            let mut items = chip_menu_items(is_suppressed, sel_count, &targets);
                            // The folder entries of the other History layouts, after Edit.
                            items.splice(1..1, crate::timeline_folders::menu_items(app, &targets, &[]));
                            if targets.as_slice() == [fid]
                                && let Some(feature) = app.session.doc.feature(fid)
                            {
                                let extra = crate::timeline::convert_blend_items(&feature.kind, fid);
                                if !extra.is_empty()
                                    && let Some(pos) = items.iter().position(|item| item.id == "ui.findBrowser")
                                {
                                    items.splice(pos + 1..pos + 1, extra);
                                }
                            }
                            if let Some(picked) = Menu::context_items(&resp, &items) {
                                match picked.id.as_str() {
                                    // The History menu's commands: Find in Browser and in-place Fillet <-> Chamfer conversion.
                                    "ui.findBrowser" | "solid.convert_blend" => {
                                        crate::context_menu::run_item(app, &picked, chip_rect.left_top());
                                    }
                                    "edit" => {
                                        action_to_edit = Some(fid);
                                    }
                                    "timeline.move_to_group" => crate::context_menu::run_item(app, &picked, chip_rect.left_top()),
                                    "ui.groupFeatures" => {
                                        // As the 1D timeline groups: folded, with its name to type.
                                        let parent = crate::timeline_folders::group_parent(&app.session.doc.timeline_groups, &targets, &[]);
                                        if let Some(gid) = crate::timeline_folders::group(app, &targets, &[], parent, chip_rect.left_top()) {
                                            state.folded_groups.insert(gid);
                                        }
                                    }
                                    "rename" => {
                                        let f_name = app.session.doc.feature(fid).map(|f| f.name.clone()).unwrap_or_default();
                                        app.dialog = Some(crate::dialogs::Dialog::rename(fid, &f_name));
                                    }
                                    "suppress" => {
                                        let base_targets = if state.selected_features.contains(&fid) {
                                            state.selected_features.iter().copied().collect::<Vec<_>>()
                                        } else {
                                            vec![fid]
                                        };
                                        state.separately_suppressed_features.retain(|id| app.session.doc.feature(*id).is_some_and(|f| f.suppressed));

                                        let target_features = if is_suppressed {
                                            dep_graph.collect_unsuppression_with_mode(
                                                &app.session.doc,
                                                &base_targets,
                                                app.preferences.timeline_2d_unsuppress_mode,
                                                &state.separately_suppressed_features,
                                            )
                                        } else {
                                            for &id in &base_targets {
                                                state.separately_suppressed_features.insert(id);
                                            }
                                            dep_graph.collect_suppression_cascade_for_set(&base_targets)
                                        };
                                        let _ = app.run_heavy(
                                            "timeline.suppress",
                                            serde_json::json!({
                                                "features": target_features,
                                                "suppressed": !is_suppressed,
                                            }),
                                        );
                                    }
                                    "rollback" => {
                                        let _ = app.run_heavy("timeline.roll_to", serde_json::json!({ "feature": fid }));
                                    }
                                    "delete" => {
                                        crate::timeline::delete_features(app, targets);
                                    }
                                    _ => {}
                                }
                                // The command may have changed the design already: the next chips read it as it is.
                                suppressed_ids = DependencyGraph::suppressed_ids(&app.session.doc);
                            }
                        }
                    }
                }
            }
            VisualColumn::FoldedGroup { .. } => {
                // Handled in Step 9b after header background so the integrated header cap is visible on Tier 2
            }
        }
    }

    // 9. Paint Two-Tier Header Track
    if m_is_open {
        paint_two_tier_header(
            &painter,
            ui,
            app,
            total_rect,
            grid_origin_x,
            grid_right,
            state.scroll_x,
            &visual_columns,
            marker_visual_col,
            marker_slot,
            total_features,
            accent,
            &t,
            &mut state,
        );
    }

    // 9b. Paint Folded Group Virtual Chips (starts on Tier 2 of Header, spans component tracks)
    for (col_idx, col) in visual_columns.iter().enumerate() {
        if !m_is_open {
            break;
        }
        let col_x = grid_origin_x + col_idx as f32 * COL_WIDTH - state.scroll_x;
        if col_x + COL_WIDTH < grid_origin_x || col_x > grid_right {
            continue;
        }

        if let VisualColumn::FoldedGroup { group_id, features } = col {
            let card_top = total_rect.top() + HEADER_BANNER_HEIGHT + HEADER_T1_HEIGHT + 2.0;
            let card_bottom = ((total_rect.top() + HEADER_TOTAL_HEIGHT + component_ids.len().max(1) as f32 * ROW_HEIGHT - 6.0 - state.scroll_y
                + state.overscroll_y)
                .min(total_rect.bottom() - 6.0))
            .max(card_top + HEADER_T2_HEIGHT + 24.0);
            let card_height = card_bottom - card_top;
            let card_rect = Rect::from_min_size(pos2(col_x + (COL_WIDTH - CHIP_WIDTH) / 2.0, card_top), vec2(CHIP_WIDTH, card_height));

            let is_active = col_idx < marker_visual_col;
            let is_group_selected = features.iter().any(|id| state.is_selected(*id));

            let grp_name = app
                .session
                .doc
                .timeline_groups
                .iter()
                .find(|g| g.id == *group_id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| format!("Group {group_id}"));

            let header_cap_rect = Rect::from_min_size(card_rect.left_top(), vec2(card_rect.width(), HEADER_T2_HEIGHT - 2.0));
            crate::scenario::publish_handle(&format!("group_card:{}", grp_name), header_cap_rect.center());

            let resp = ui.interact(card_rect, ui.scope_id().with(("grp_card", *group_id)), Sense::click_and_drag());
            if resp.hovered() {
                state.hovered_group = Some(*group_id);
                if let Some(pos) = pointer_pos
                    && header_cap_rect.contains(pos)
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }

            if resp.clicked() {
                if let Some(pos) = pointer_pos
                    && header_cap_rect.contains(pos)
                {
                    state.set_group_folded(*group_id, false);
                } else {
                    // Like a plain chip click, the group's features replace any Browser picks too.
                    crate::browser::let_go_of_picks(app);
                    state.selected_joints.clear();
                    state.selected_features.clear();
                    for &fid in features {
                        state.selected_features.insert(fid);
                    }
                }
            }
            if resp.double_clicked() {
                state.toggle_group_fold(*group_id);
            }

            // Rich hover tooltip
            let mut tooltip_feats = Vec::new();
            for &fid in features {
                if let Some(f) = app.session.doc.feature(fid) {
                    let step = dep_graph.id_to_index.get(&fid).copied().unwrap_or(0) + 1;
                    let comp_name = component_names.get(&f.component).map(|s| s.as_str()).unwrap_or("Component");
                    tooltip_feats.push((step, f.name.as_str(), comp_name));
                }
            }
            let tip = Timeline2DState::format_group_tooltip(&grp_name, &tooltip_feats, is_active);
            let resp = resp.on_hover_text(tip);

            // Group Context Menu
            let gid = *group_id;
            let g_name = grp_name.clone();
            let items = vec![
                crate::ui_kit::Item::action("fold", tr!("ui.timeline_2d_open_group"), "folder"),
                crate::ui_kit::Item::action("rename", tr!("ui.timeline_2d_rename_group"), "rename"),
                crate::ui_kit::Item::action("ungroup", tr!("ui.timeline_2d_delete_group_expand"), "folder"),
                crate::ui_kit::Item::action("delete", tr!("ui.timeline_2d_delete_group_all"), "delete"),
            ];
            if let Some(picked) = Menu::context_items(&resp, &items) {
                match picked.id.as_str() {
                    "fold" => {
                        state.set_group_folded(gid, false);
                    }
                    "rename" => {
                        app.dialog = Some(crate::dialogs::Dialog::rename_group(gid, &g_name));
                    }
                    "ungroup" => {
                        let _ = app.run_heavy("timeline.ungroup", serde_json::json!({ "group": gid }));
                    }
                    "delete" => {
                        let contents = crate::timeline_left::folder_features(app, &[gid]);
                        crate::timeline::delete_folders(app, vec![gid], contents);
                    }
                    _ => {}
                }
            }

            paint_virtual_group_chip(&painter, card_rect, &grp_name, features.len(), is_active, is_group_selected, &t);
        }
    }

    // 10. Paint Pinned Left Headers & Transport Controls
    paint_pinned_left(&painter, ui, app, total_rect, &component_ids, &component_names, state.scroll_y, state.overscroll_y, floating, &t);

    // 11. Paint Extended Rollback Marker
    let (line_x, pin_x) = if marker_visual_col == 0 {
        (grid_origin_x + 4.0 - state.scroll_x, grid_origin_x + 4.0 + 7.0 - state.scroll_x)
    } else {
        let normal_x = grid_origin_x + marker_visual_col.min(num_columns) as f32 * COL_WIDTH - state.scroll_x;
        (normal_x, normal_x)
    };

    if m_is_open && pin_x >= grid_origin_x - 20.0 && pin_x <= grid_right + 20.0 {
        let t1_top = total_rect.top() + HEADER_BANNER_HEIGHT;
        let pin_center = pos2(pin_x, t1_top + HEADER_T1_HEIGHT / 2.0);
        let line_top = t1_top + HEADER_T1_HEIGHT;
        let tracks_top = total_rect.top() + HEADER_TOTAL_HEIGHT;
        let scrollbar_pad = if m_max_scroll_x > 0.0 { 8.0 } else { 2.0 };
        let line_bottom = (total_rect.bottom() - scrollbar_pad).max(tracks_top + 4.0);
        let m_section_rect = modeling_rect.unwrap_or(grid_rect);

        let head_hit_rect = Rect::from_min_max(pos2(pin_x - 8.0, t1_top), pos2(pin_x + 8.0, tracks_top)).intersect(m_section_rect);
        let line_half_left = 6.0;
        let line_half_right = if marker_visual_col == 0 { 2.5 } else { 6.0 };
        let line_hit_rect =
            Rect::from_min_max(pos2(line_x - line_half_left, tracks_top), pos2(line_x + line_half_right, line_bottom)).intersect(grid_rect);

        let head_resp = ui.interact(head_hit_rect, ui.scope_id().with("marker_head_2d"), Sense::click_and_drag());
        let line_resp = ui.interact(line_hit_rect, ui.scope_id().with("marker_line_2d"), Sense::click_and_drag());

        crate::scenario::publish_handle("timeline_2d:marker_head", pin_center);
        if line_hit_rect.is_positive() {
            crate::scenario::publish_handle("timeline_2d:marker_line", line_hit_rect.center());
        }

        let marker_hovered = head_resp.hovered() || line_resp.hovered();
        let marker_dragged = head_resp.dragged() || line_resp.dragged();

        if marker_dragged {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if marker_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }

        if marker_dragged && let Some(pos) = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())) {
            let target_visual_col = ((pos.x - grid_origin_x + state.scroll_x) / COL_WIDTH).round().max(0.0) as usize;
            let target_visual_col = target_visual_col.min(num_columns);
            if target_visual_col != marker_visual_col {
                let target_slot = if target_visual_col < num_columns {
                    visual_columns[target_visual_col]
                        .feature_ids()
                        .first()
                        .and_then(|&fid| dep_graph.id_to_index.get(&fid).copied())
                        .unwrap_or(total_features)
                } else {
                    total_features
                };
                if target_slot != marker_slot {
                    let params = if target_slot < total_features { serde_json::json!({ "position": target_slot }) } else { serde_json::json!({}) };
                    let _ = app.run_heavy("timeline.roll_to", params);
                }
            }
            ui.ctx().request_repaint();
        }

        let p_m = painter.with_clip_rect(m_section_rect);
        let line_width = if marker_hovered || marker_dragged { 3.0 } else { 2.5 };

        // Vertical marker line through Tier 2 and component tracks (clipped to modeling section)
        p_m.line_segment([pos2(line_x, line_top), pos2(line_x, line_bottom - MARKER_FOOT_OVERLAP)], Stroke::new(line_width, accent.color));

        // Bottom of the vertical line: a down arrowhead while component rows are out of sight below
        p_m.add(marker_foot(line_x, line_bottom, accent.color, state.scroll_y + 0.5 < max_scroll_y));

        // Square pin handle in Tier 1 contacting vertical line
        let pin_size = if marker_hovered || marker_dragged { vec2(15.0, 15.0) } else { vec2(14.0, 14.0) };
        let square_rect = Rect::from_center_size(pin_center, pin_size);
        let (pin_bg, inner_col) = if marker_hovered || marker_dragged { (accent.color, t.timeline) } else { (t.timeline, accent.color) };
        p_m.rect_filled(square_rect, 2.5, pin_bg);
        p_m.rect_stroke(square_rect, 2.5, Stroke::new(2.0, accent.color), StrokeKind::Inside);
        let inner_rect = Rect::from_center_size(pin_center, vec2(4.0, 4.0));
        p_m.rect_filled(inner_rect, 1.0, inner_col);
    }

    // 11b. Paint Movable Corridor Brackets on top of grid tracks and the marker line
    if let Some((min_col, max_col)) = visual_corridor {
        let tracks_height = num_tracks.max(1) as f32 * ROW_HEIGHT;
        let content_tracks_top = grid_rect.top() - state.scroll_y + state.overscroll_y;
        let content_tracks_bottom = content_tracks_top + tracks_height;

        let bracket_top = (content_tracks_top + 4.0).max(grid_rect.top() + 4.0);
        let bracket_bottom = (content_tracks_bottom - 4.0).min(grid_rect.bottom() - 4.0);

        paint_movable_corridor_brackets(
            &grid_painter,
            grid_origin_x,
            state.scroll_x,
            bracket_top,
            bracket_bottom,
            min_col,
            max_col,
            marker_visual_col,
            &t,
        );
    }

    // 11c. Paint Splitter and Post-Modeling Assembly Track Section
    if let Some(strip_m) = strip_modeling_rect {
        super::assembly::paint_collapsed_strip(&painter, ui, strip_m, true, num_columns, &mut state, &t);
    }

    if let Some(sp) = splitter_rect {
        super::assembly::paint_splitter(
            &painter,
            ui,
            sp,
            available_track_space,
            grid_origin_x,
            state.is_modeling_collapsed,
            state.is_assembly_collapsed,
            &mut state,
            &t,
        );
    }

    if let Some(a_rect) = assembly_rect {
        super::assembly::paint_assembly_section(
            &painter,
            ui,
            app,
            a_rect,
            assembly_content_width,
            assembly_grid_cols,
            whole_cols,
            fractional_width,
            &component_ids,
            &visual_joints,
            active_comp_id,
            &mut state,
            &t,
        );
    }

    if let Some(strip_a) = strip_assembly_rect {
        super::assembly::paint_collapsed_strip(&painter, ui, strip_a, false, num_joints, &mut state, &t);
    }

    // 12. Active Drag-and-Drop Processing for Feature Action Chips (Horizontal Reordering)
    if let Some(super::state::DragTarget::Feature { id: drag_fid, start_col, track_idx, current_pos: last_pos }) = state.drag {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.drag = None;
        } else {
            let current_pos = pointer_pos.unwrap_or(last_pos);
            state.drag = Some(super::state::DragTarget::Feature { id: drag_fid, start_col, track_idx, current_pos });

            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();

            let content_tracks_top = grid_rect.top() - state.scroll_y + state.overscroll_y;
            let col_f = (current_pos.x - grid_origin_x + state.scroll_x) / COL_WIDTH;
            let target_visual_col = (col_f.floor() as isize).clamp(0, (num_columns.saturating_sub(1)) as isize) as usize;

            // Constrained to the original component track row horizontally
            let mut single_sel = BTreeSet::new();
            single_sel.insert(drag_fid);
            let drag_corridor = dragged_checked.or_else(|| compute_visual_corridor(&visual_columns, dep_graph, &single_sel));
            let is_valid_drop = drag_corridor.is_some_and(|(min_c, max_c)| target_visual_col >= min_c && target_visual_col <= max_c);

            // A. Target cell highlight in grid (constrained to origin track row)
            let target_cell_x = grid_origin_x + target_visual_col as f32 * COL_WIDTH - state.scroll_x;
            let target_cell_y = content_tracks_top + track_idx as f32 * ROW_HEIGHT;
            let target_cell_rect = Rect::from_min_size(pos2(target_cell_x, target_cell_y), vec2(COL_WIDTH, ROW_HEIGHT));

            if target_cell_rect.intersects(grid_rect) {
                let cell_tint = if is_valid_drop { t.form_success.gamma_multiply(0.12) } else { t.error.gamma_multiply(0.12) };
                let cell_stroke = if is_valid_drop { Stroke::new(1.5, t.form_success) } else { Stroke::new(1.5, t.error) };
                grid_painter.rect_filled(target_cell_rect, 0.0, cell_tint);
                grid_painter.rect_stroke(target_cell_rect, 0.0, cell_stroke, StrokeKind::Inside);
            }

            // B. Vertical insertion drop bar
            if target_visual_col != start_col && is_valid_drop {
                let bar_x = if target_visual_col > start_col { target_cell_x + COL_WIDTH } else { target_cell_x };
                let bar_rect = Rect::from_min_max(pos2(bar_x - 1.5, target_cell_y + 3.0), pos2(bar_x + 1.5, target_cell_y + ROW_HEIGHT - 3.0));
                grid_painter.rect_filled(bar_rect, 1.0, t.sketch_accent);
            }

            // C. Floating dragged chip locked to horizontal rail of its component track
            if let Some(f) = app.session.doc.feature(drag_fid) {
                let track_center_y = target_cell_y + ROW_HEIGHT / 2.0;
                let float_center = pos2(current_pos.x, track_center_y);
                let float_rect = Rect::from_center_size(float_center, vec2(CHIP_WIDTH * 1.08, CHIP_WIDTH * 1.08));
                let stroke_col = if is_valid_drop { t.form_success } else { t.error };
                painter.rect_filled(float_rect, egui::CornerRadius::same(t.radius_sm), t.panel);
                painter.rect_stroke(float_rect, egui::CornerRadius::same(t.radius_sm), Stroke::new(2.0, stroke_col), StrokeKind::Inside);

                let icon = crate::timeline::icon_of(&f.kind);
                let icon_rect = Rect::from_center_size(float_rect.center(), vec2(20.0, 20.0));
                crate::icons::paint_ink(&painter, icon_rect, icon, stroke_col);
                if dep_graph.is_suppressed(&app.session.doc, drag_fid) {
                    crate::icons::paint_icon(&painter, icon_rect, "suppress", 0.5);
                }
            }

            // D. Finalize drop on mouse button release (horizontal reorder only)
            if ui.input(|i| i.pointer.any_released()) {
                state.drag = None;
                let mut changed = false;

                if target_visual_col != start_col && is_valid_drop {
                    let target_fid = if target_visual_col > start_col {
                        visual_columns.get(target_visual_col).and_then(|vc| vc.feature_ids().last().copied())
                    } else {
                        visual_columns.get(target_visual_col).and_then(|vc| vc.feature_ids().first().copied())
                    };
                    if let Some(tfid) = target_fid
                        && let Some(&to_slot) = dep_graph.id_to_index.get(&tfid)
                    {
                        let is_active = target_visual_col < marker_visual_col;
                        let res = app.run_heavy(
                            "timeline.reorder",
                            serde_json::json!({
                                "feature": drag_fid,
                                "position": to_slot,
                                "active": is_active,
                            }),
                        );
                        if res.is_ok() {
                            changed = true;
                        }
                    }
                }

                if changed {
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    if let Some((fid, modifiers)) = clicked_chip
        && !crate::timeline::pick_feature_into_dialog(app, fid, modifiers)
    {
        if modifiers.shift {
            keep_other_selection = modifiers.command || modifiers.ctrl;
            if !keep_other_selection {
                crate::browser::let_go_of_picks(app);
                state.selected_joints.clear();
            }
            state.select_range(&dep_graph.features, fid, keep_other_selection);
        } else if modifiers.command || modifiers.ctrl {
            keep_other_selection = true;
            state.toggle_selection(fid);
        } else if !modifiers.any() && crate::browser::pick_sketch_into_dialog(app, fid) {
            // The open form took every profile of the sketch (#6106, #7381).
        } else {
            // A plain click selects the feature alone, as in the 1D timeline.
            crate::browser::let_go_of_picks(app);
            state.selected_joints.clear();
            state.select_single(fid);
        }
    }

    if let Some(edit_id) = action_to_edit {
        app.edit_feature(edit_id);
    }

    // 13. Horizontal Scrollbar for Modeling Track when content overflows
    if let Some(m_r) = modeling_rect
        && m_max_scroll_x > 0.0
    {
        let bar_h = 6.0;
        let bar_y = m_r.bottom() - bar_h - 1.0;
        let slot_rect = Rect::from_min_size(pos2(grid_origin_x, bar_y), vec2(m_r.width(), bar_h));
        let p_sb = painter.with_clip_rect(m_r);
        p_sb.rect_filled(slot_rect, 0.0, t.timeline.gamma_multiply(0.4));

        let ratio = (m_r.width() / modeling_content_width).clamp(0.05, 1.0);
        let pill_w = (m_r.width() * ratio).max(24.0);
        let scroll_frac = (state.scroll_x / m_max_scroll_x).clamp(0.0, 1.0);
        let pill_x = grid_origin_x + scroll_frac * (m_r.width() - pill_w);
        let pill_rect = Rect::from_min_size(pos2(pill_x, bar_y), vec2(pill_w, bar_h));

        let pill_resp = ui.interact(pill_rect, ui.scope_id().with("modeling_h_scrollbar"), Sense::drag());
        if pill_resp.dragged() {
            let dx = pill_resp.drag_delta().x;
            let available_travel = (m_r.width() - pill_w).max(1.0);
            state.scroll_x = (state.scroll_x + dx * (m_max_scroll_x / available_travel)).clamp(0.0, m_max_scroll_x);
            ui.ctx().request_repaint();
        }

        let pill_color = if pill_resp.hovered() || pill_resp.dragged() { accent.color } else { t.border.gamma_multiply(0.6) };
        p_sb.rect_filled(pill_rect, 3.0, pill_color);
    }

    // 14. Unified Vertical Scrollbar across component tracks when height overflows
    if max_scroll_y > 0.0 {
        let bar_w = 6.0;
        let right_x = total_rect.right() - bar_w - 2.0;
        let bar_top = total_rect.top() + HEADER_TOTAL_HEIGHT;
        let bar_height = (total_rect.height() - HEADER_TOTAL_HEIGHT).max(1.0);
        let slot_rect = Rect::from_min_size(pos2(right_x, bar_top), vec2(bar_w, bar_height));
        let p_vsb = painter.with_clip_rect(total_rect);
        p_vsb.rect_filled(slot_rect, 0.0, t.timeline.gamma_multiply(0.4));

        let ratio = (bar_height / content_height).clamp(0.05, 1.0);
        let pill_h = (bar_height * ratio).max(24.0);
        let scroll_frac = (state.scroll_y / max_scroll_y).clamp(0.0, 1.0);
        let pill_y = bar_top + scroll_frac * (bar_height - pill_h);
        let pill_rect = Rect::from_min_size(pos2(right_x, pill_y), vec2(bar_w, pill_h));

        let pill_resp = ui.interact(pill_rect, ui.scope_id().with("timeline_v_scrollbar"), Sense::drag());
        if pill_resp.dragged() {
            let dy = pill_resp.drag_delta().y;
            let available_travel = (bar_height - pill_h).max(1.0);
            state.scroll_y = (state.scroll_y + dy * (max_scroll_y / available_travel)).clamp(0.0, max_scroll_y);
            ui.ctx().request_repaint();
        }

        let pill_color = if pill_resp.hovered() || pill_resp.dragged() { t.text } else { t.border.gamma_multiply(0.6) };
        p_vsb.rect_filled(pill_rect, 3.0, pill_color);
    }

    if state.selected_features != selection_before {
        push_feature_selection(app, &state.selected_features, keep_other_selection);
    }

    // Persist state in egui memory
    state.store_scoped(ui.ctx(), Some(app.session.uid));
}

/// Sends the 2D Timeline's feature selection to the session through `select.set`, so Delete, the
/// 3D view and agents see it. `keep_other` keeps selected faces, edges and the like, as a Ctrl
/// click in the 1D timeline does; otherwise the features replace the whole selection.
fn push_feature_selection(app: &mut SolveApp, features: &BTreeSet<u64>, keep_other: bool) {
    use solidcraft_engine::Sel;
    let mut items: Vec<Sel> =
        if keep_other { app.session.selection.iter().filter(|s| !matches!(s, Sel::Feature { .. })).cloned().collect() } else { Vec::new() };
    items.extend(features.iter().map(|&id| Sel::Feature { id }));
    let _ = app.run("select.set", serde_json::json!({ "items": items }));
}

/// Helper: constructs visual columns respecting folded group states.
fn build_visual_columns(doc: &Document, folded_groups: &BTreeSet<ObjectId>) -> Vec<VisualColumn> {
    let features: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
    visual_columns_for(&features, &doc.timeline_groups, folded_groups)
}

/// The columns for features in timeline order. A folded folder takes in the features of the
/// folders nested in it as well as its own, as the 1D timeline does (#24364); an open folder's
/// columns name the innermost folder each feature is in.
fn visual_columns_for(features: &[u64], groups: &[solidcraft_engine::doc::TimelineGroup], folded_groups: &BTreeSet<ObjectId>) -> Vec<VisualColumn> {
    let parent_of: HashMap<ObjectId, Option<ObjectId>> = groups.iter().map(|g| (g.id, g.parent)).collect();
    let mut outermost_folded: HashMap<ObjectId, Option<ObjectId>> = HashMap::with_capacity(groups.len());
    if !folded_groups.is_empty() {
        for g in groups {
            let mut outermost = None;
            let mut current = Some(g.id);
            for _ in 0..groups.len() {
                let Some(id) = current else { break };
                if folded_groups.contains(&id) {
                    outermost = Some(id);
                }
                current = parent_of.get(&id).copied().flatten();
            }
            outermost_folded.insert(g.id, outermost);
        }
    }
    let mut feature_group: HashMap<u64, ObjectId> = HashMap::new();
    for g in groups {
        for &fid in &g.features {
            feature_group.entry(fid).or_insert(g.id);
        }
    }

    let folded_owner = |fid: u64| feature_group.get(&fid).and_then(|gid| outermost_folded.get(gid).copied().flatten());

    let mut columns = Vec::new();
    let mut i = 0;
    while let Some(&id) = features.get(i) {
        if let Some(folded) = folded_owner(id) {
            let mut grp_features = Vec::new();
            while let Some(&fid) = features.get(i) {
                if folded_owner(fid) != Some(folded) {
                    break;
                }
                grp_features.push(fid);
                i += 1;
            }
            columns.push(VisualColumn::FoldedGroup { group_id: folded, features: grp_features });
            continue;
        }
        columns.push(VisualColumn::Features { step_number: i + 1, features: vec![id], open_group: feature_group.get(&id).copied() });
        i += 1;
    }
    columns
}

/// Helper: paints the Two-Tier Header track (Banner + Tier 1: Step numbers + Tier 2: Folders/Features).
#[allow(clippy::too_many_arguments)]
fn paint_two_tier_header(
    p: &egui::Painter,
    ui: &mut Ui,
    app: &mut SolveApp,
    total_rect: Rect,
    grid_origin_x: f32,
    grid_right: f32,
    scroll_x: f32,
    columns: &[VisualColumn],
    marker_visual_col: usize,
    marker_slot: usize,
    total_features: usize,
    accent: solidcraft_theme::TabAccent,
    t: &Tokens,
    state: &mut Timeline2DState,
) {
    let header_rect = Rect::from_min_max(pos2(grid_origin_x, total_rect.top()), pos2(grid_right, total_rect.top() + HEADER_TOTAL_HEIGHT));
    let header_rounding = egui::CornerRadius { nw: 0, ne: t.radius_lg, sw: 0, se: 0 };
    p.rect_filled(header_rect, header_rounding, t.timeline);

    // Top Banner
    let banner_rect = Rect::from_min_max(pos2(grid_origin_x, total_rect.top()), pos2(grid_right, total_rect.top() + HEADER_BANNER_HEIGHT));
    p.rect_filled(banner_rect, 0.0, t.panel);
    p.line_segment([banner_rect.left_bottom(), banner_rect.right_bottom()], Stroke::new(1.0, t.border.gamma_multiply(0.4)));

    // Diamond icon + Title + Count Badge
    crate::ui_kit::paint_anchored(
        p,
        pos2(banner_rect.left() + 10.0, banner_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "◆",
        FontId::proportional(t.font_small),
        accent.color,
    );
    let heading_rect = crate::ui_kit::paint_anchored(
        p,
        pos2(banner_rect.left() + 24.0, banner_rect.center().y),
        egui::Align2::LEFT_CENTER,
        solidcraft_ui_text::tr_label("MODELING FEATURES"),
        FontId::proportional(t.font_small),
        t.text,
    );
    let count_text = tr!("ui.timeline_2d_steps_badge", count = &total_features.to_string());
    let badge_left = (banner_rect.left() + 146.0).max(heading_rect.right() + 6.0);
    let badge_rect = Rect::from_min_size(pos2(badge_left, banner_rect.center().y - 8.0), vec2(58.0, 16.0));
    p.rect_filled(badge_rect, 3.0, accent.color.gamma_multiply(0.18));
    p.rect_stroke(badge_rect, 3.0, Stroke::new(1.0, accent.color.gamma_multiply(0.4)), StrokeKind::Inside);
    crate::ui_kit::paint_anchored(p, badge_rect.center(), egui::Align2::CENTER_CENTER, count_text, FontId::monospace(t.font_badge), accent.color);

    // Right side: Active summary and quick transport buttons
    if banner_rect.width() > 320.0 {
        let active_features = app.session.doc.features.iter().take(marker_slot.min(total_features)).filter(|f| !f.suppressed).count();
        let active_summary = tr!("ui.timeline_2d_active_summary", active = &active_features.to_string(), total = &total_features.to_string());
        crate::ui_kit::paint_anchored(
            p,
            pos2(banner_rect.right() - 85.0, banner_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            active_summary,
            FontId::monospace(t.font_small),
            accent.color,
        );

        let btn_b = Rect::from_center_size(pos2(banner_rect.right() - 65.0, banner_rect.center().y), vec2(16.0, 16.0));
        let btn_f = Rect::from_center_size(pos2(banner_rect.right() - 44.0, banner_rect.center().y), vec2(16.0, 16.0));
        let btn_e = Rect::from_center_size(pos2(banner_rect.right() - 22.0, banner_rect.center().y), vec2(18.0, 16.0));

        let resp_b = ui.interact(btn_b, ui.scope_id().with("m_step_back"), Sense::click());
        let resp_f = ui.interact(btn_f, ui.scope_id().with("m_step_forward"), Sense::click());
        let resp_e = ui.interact(btn_e, ui.scope_id().with("m_step_end"), Sense::click());

        let ink_b = if resp_b.hovered() { t.text } else { t.text_dim };
        let ink_f = if resp_f.hovered() { t.text } else { t.text_dim };
        let ink_e = if resp_e.hovered() { t.text } else { t.text_dim };
        crate::ui_kit::icons::glyphs::transport_glyph(p, btn_b.center(), "back", ink_b);
        crate::ui_kit::icons::glyphs::transport_glyph(p, btn_f.center(), "forward", ink_f);
        crate::ui_kit::icons::glyphs::transport_glyph(p, btn_e.center(), "last", ink_e);

        if resp_b.clicked() && marker_slot > 0 {
            let pos = marker_slot - 1;
            let _ = app.run_heavy("timeline.roll_to", serde_json::json!({ "position": pos }));
            ui.ctx().request_repaint();
        }
        if resp_f.clicked() && marker_slot < total_features {
            let pos = marker_slot + 1;
            let params = if pos < total_features { serde_json::json!({ "position": pos }) } else { serde_json::json!({}) };
            let _ = app.run_heavy("timeline.roll_to", params);
            ui.ctx().request_repaint();
        }
        if resp_e.clicked() {
            let _ = app.run_heavy("timeline.roll_to", serde_json::json!({}));
            ui.ctx().request_repaint();
        }
    }

    let t1_top = total_rect.top() + HEADER_BANNER_HEIGHT;
    let t2_top = t1_top + HEADER_T1_HEIGHT;

    // Tier 1 / Tier 2 separator line
    p.line_segment([pos2(grid_origin_x, t2_top), pos2(grid_right, t2_top)], Stroke::new(1.0, t.border.gamma_multiply(0.4)));
    // Header bottom border
    p.line_segment(
        [pos2(grid_origin_x, total_rect.top() + HEADER_TOTAL_HEIGHT), pos2(grid_right, total_rect.top() + HEADER_TOTAL_HEIGHT)],
        Stroke::new(1.0, t.border),
    );

    let mono_font = FontId::monospace(t.font_small);

    for (col_idx, col) in columns.iter().enumerate() {
        let col_x = grid_origin_x + col_idx as f32 * COL_WIDTH - scroll_x;
        if col_x + COL_WIDTH < grid_origin_x || col_x > grid_right {
            continue;
        }

        // Notch indicator
        let notch_x = col_x + COL_WIDTH / 2.0;
        let is_step_active = col_idx < marker_visual_col;
        let tick_color = if is_step_active { accent.color } else { t.border.gamma_multiply(0.4) };
        p.line_segment([pos2(notch_x, t1_top + 2.0), pos2(notch_x, t1_top + 6.0)], Stroke::new(1.0, tick_color));

        match col {
            VisualColumn::Features { step_number, .. } => {
                let text_color = if is_step_active { accent.color } else { t.text_dim.gamma_multiply(0.6) };

                // Tier 1: Step number
                crate::ui_kit::paint_anchored(
                    p,
                    pos2(notch_x, t1_top + HEADER_T1_HEIGHT / 2.0 + 2.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{step_number:02}"),
                    mono_font.clone(),
                    text_color,
                );

                let t1_rect = Rect::from_min_size(pos2(col_x, t1_top), vec2(COL_WIDTH, HEADER_T1_HEIGHT));
                let resp = ui.interact(t1_rect, ui.scope_id().with(("step_number_click", col_idx)), Sense::click());
                if resp.clicked() {
                    let target_slot = col
                        .feature_ids()
                        .first()
                        .and_then(|&fid| app.session.doc.features.iter().position(|feat| feat.id == fid))
                        .unwrap_or(*step_number);
                    let _ = app.run_heavy("timeline.roll_to", serde_json::json!({ "position": target_slot }));
                    ui.ctx().request_repaint();
                }
            }
            VisualColumn::FoldedGroup { .. } => {
                // Tier 1: Dash (-) in group column
                crate::ui_kit::paint_anchored(
                    p,
                    pos2(notch_x, t1_top + HEADER_T1_HEIGHT / 2.0 + 2.0),
                    egui::Align2::CENTER_CENTER,
                    "-",
                    mono_font.clone(),
                    if is_step_active { accent.color } else { t.text_dim.gamma_multiply(0.6) },
                );
            }
        }
    }

    // Tier 2: Open group banners spanning contiguous member columns
    let mut i = 0;
    while i < columns.len() {
        if let VisualColumn::Features { open_group: Some(grp_id), .. } = columns[i] {
            let start_col = i;
            let is_active = start_col < marker_visual_col;
            while i + 1 < columns.len() {
                if let VisualColumn::Features { open_group: Some(next_gid), .. } = columns[i + 1]
                    && next_gid == grp_id
                {
                    i += 1;
                    continue;
                }
                break;
            }
            let end_col = i;
            let start_x = grid_origin_x + start_col as f32 * COL_WIDTH - scroll_x;
            let end_x = grid_origin_x + (end_col + 1) as f32 * COL_WIDTH - scroll_x;

            if end_x > grid_origin_x && start_x < grid_right {
                let banner_rect = Rect::from_min_max(
                    pos2(start_x.max(grid_origin_x) + 3.0, t2_top + 2.0),
                    pos2(end_x.min(grid_right) - 3.0, total_rect.top() + HEADER_TOTAL_HEIGHT - 2.0),
                );
                let resp = ui.interact(banner_rect, ui.scope_id().with(("grp_close_pill", grp_id)), Sense::click());
                if resp.clicked() {
                    state.set_group_folded(grp_id, true);
                }
                let grp_name =
                    app.session.doc.timeline_groups.iter().find(|g| g.id == grp_id).map(|g| g.name.clone()).unwrap_or_else(|| "Group".to_string());
                crate::scenario::publish_handle(&format!("group_pill:{}", grp_name), banner_rect.center());

                let pill_color = if is_active { t.accent.gamma_multiply(0.2) } else { t.text_dim.gamma_multiply(0.2) };
                let stroke_color = if is_active { t.accent.gamma_multiply(0.45) } else { t.border };
                let text_color = if is_active { t.accent } else { t.text_dim };

                let member_count = end_col - start_col + 1;
                let max_title_width = (banner_rect.width() - 22.0).max(0.0);
                let font = FontId::proportional(t.font_small);
                let (displayed_title, is_truncated) = fit_group_banner_title(p, &grp_name, member_count, max_title_width, font.clone(), text_color);

                let tooltip = if is_truncated { format!("{grp_name} ({member_count})\nClick to fold") } else { format!("Click to fold {grp_name}") };
                let resp = resp.on_hover_text(tooltip);

                let gid = grp_id;
                let g_name = grp_name.clone();
                let items = vec![
                    crate::ui_kit::Item::action("fold", tr!("ui.timeline_2d_close_group"), "folder"),
                    crate::ui_kit::Item::action("rename", tr!("ui.timeline_2d_rename_group"), "rename"),
                    crate::ui_kit::Item::action("ungroup", tr!("ui.timeline_2d_delete_group_expand"), "folder"),
                    crate::ui_kit::Item::action("delete", tr!("ui.timeline_2d_delete_group_all"), "delete"),
                ];
                if let Some(picked) = Menu::context_items(&resp, &items) {
                    match picked.id.as_str() {
                        "fold" => {
                            state.set_group_folded(gid, true);
                        }
                        "rename" => {
                            app.dialog = Some(crate::dialogs::Dialog::rename_group(gid, &g_name));
                        }
                        "ungroup" => {
                            let _ = app.run_heavy("timeline.ungroup", serde_json::json!({ "group": gid }));
                        }
                        "delete" => {
                            let contents = crate::timeline_left::folder_features(app, &[gid]);
                            crate::timeline::delete_folders(app, vec![gid], contents);
                        }
                        _ => {}
                    }
                }

                p.rect_filled(banner_rect, 4.0, pill_color);
                p.rect_stroke(banner_rect, 4.0, Stroke::new(1.0, stroke_color), StrokeKind::Inside);

                let p_banner = p.with_clip_rect(banner_rect);

                // Folder icon
                let icon_rect = Rect::from_center_size(pos2(banner_rect.left() + 10.0, banner_rect.center().y), vec2(11.0, 11.0));
                if is_active {
                    crate::icons::paint_icon(&p_banner, icon_rect, "folder", 1.0);
                } else {
                    crate::icons::paint_greyscale(&p_banner, icon_rect, "folder", None, 1.0);
                }

                if !displayed_title.is_empty() {
                    let galley = p_banner.layout_no_wrap(displayed_title, font.clone(), text_color);
                    let title_w = galley.size().x;
                    let title_pos = pos2(
                        banner_rect.left() + 18.0,
                        banner_rect.center().y - galley.size().y / 2.0 - egui::galley_cap_ink_rise(&p_banner, &galley),
                    );
                    p_banner.galley(title_pos, galley, text_color);

                    let available_right = banner_rect.width() - (title_w + 24.0);
                    let right_pos = pos2(banner_rect.right() - 6.0, banner_rect.center().y);
                    if available_right > 36.0 {
                        crate::ui_kit::paint_anchored(
                            &p_banner,
                            right_pos,
                            egui::Align2::RIGHT_CENTER,
                            "Close",
                            FontId::proportional(t.font_micro),
                            text_color,
                        );
                    }
                }
            }
        }
        i += 1;
    }
}

/// Helper: paints the stationary pinned left header (Component tracks & Transport controls).
fn paint_pinned_left(
    p: &egui::Painter,
    ui: &mut Ui,
    app: &mut SolveApp,
    total_rect: Rect,
    component_ids: &[u64],
    component_names: &BTreeMap<u64, String>,
    scroll_y: f32,
    overscroll_y: f32,
    floating: bool,
    t: &Tokens,
) {
    let pinned_rect = Rect::from_min_max(total_rect.left_top(), pos2(total_rect.left() + PINNED_LEFT_WIDTH, total_rect.bottom()));
    let pinned_rounding = egui::CornerRadius { nw: t.radius_lg, ne: 0, sw: if floating { t.radius_lg } else { 0 }, se: 0 };
    p.rect_filled(pinned_rect, pinned_rounding, t.panel);

    // Vertical seam divider
    p.line_segment([pos2(pinned_rect.right(), total_rect.top()), pos2(pinned_rect.right(), total_rect.bottom())], Stroke::new(1.0, t.border));

    // Top Banner for Pinned Left (COMPONENTS [N])
    let banner_rect = Rect::from_min_size(pinned_rect.left_top(), vec2(PINNED_LEFT_WIDTH, HEADER_BANNER_HEIGHT));
    p.rect_filled(banner_rect, egui::CornerRadius { nw: t.radius_lg, ne: 0, sw: 0, se: 0 }, t.panel);
    p.line_segment([banner_rect.left_bottom(), banner_rect.right_bottom()], Stroke::new(1.0, t.border.gamma_multiply(0.4)));

    // Components Icon + Label + Badge
    let comp_icon_rect = Rect::from_center_size(pos2(banner_rect.left() + 16.0, banner_rect.center().y), vec2(14.0, 14.0));
    crate::icons::paint_icon(p, comp_icon_rect, "component", 1.0);
    crate::ui_kit::paint_anchored(
        p,
        pos2(banner_rect.left() + 28.0, banner_rect.center().y),
        egui::Align2::LEFT_CENTER,
        solidcraft_ui_text::tr_label("COMPONENTS"),
        FontId::proportional(t.font_small),
        t.text,
    );

    let count_text = component_ids.len().to_string();
    let badge_rect = Rect::from_center_size(pos2(banner_rect.left() + 118.0, banner_rect.center().y), vec2(22.0, 15.0));
    p.rect_filled(badge_rect, 3.0, t.accent.gamma_multiply(0.2));
    p.rect_stroke(badge_rect, 3.0, Stroke::new(1.0, t.accent.gamma_multiply(0.4)), StrokeKind::Inside);
    crate::ui_kit::paint_anchored(p, badge_rect.center(), egui::Align2::CENTER_CENTER, count_text, FontId::monospace(t.font_badge), t.accent);

    // Leading Transport Header (area between HEADER_BANNER_HEIGHT and HEADER_TOTAL_HEIGHT = 42px)
    let transport_area = Rect::from_min_max(
        pos2(pinned_rect.left(), total_rect.top() + HEADER_BANNER_HEIGHT),
        pos2(pinned_rect.right(), total_rect.top() + HEADER_TOTAL_HEIGHT),
    );
    p.rect_filled(transport_area, 0.0, t.timeline);
    p.line_segment([transport_area.left_bottom(), transport_area.right_bottom()], Stroke::new(1.0, t.border));

    // The panel header carries the playback controls (`panel_runtime::production`).

    // Component rows
    let rows_clip = Rect::from_min_max(pos2(pinned_rect.left(), total_rect.top() + HEADER_TOTAL_HEIGHT), pinned_rect.right_bottom());
    let row_p = p.with_clip_rect(rows_clip);
    let active_comp_id = app.session.active_component;

    for (r_idx, &cid) in component_ids.iter().enumerate() {
        let ry = total_rect.top() + HEADER_TOTAL_HEIGHT + r_idx as f32 * ROW_HEIGHT - scroll_y + overscroll_y;
        let row_rect = Rect::from_min_size(pos2(pinned_rect.left(), ry), vec2(PINNED_LEFT_WIDTH, ROW_HEIGHT));

        if row_rect.bottom() < rows_clip.top() || row_rect.top() > rows_clip.bottom() {
            continue;
        }

        let is_active = cid == active_comp_id;
        let name = component_names.get(&cid).map(|s| s.as_str()).unwrap_or("Component");

        // Determine component visibility (matches Browser component/occurrence visibility)
        let first_path = app.session.doc.first_path(cid);
        // A placed component's eye follows its placement: its bodies are needed only for the
        // root (or a component never placed), not for every row on every frame.
        let placed = cid != 0 && !first_path.is_empty();
        let bodies = if placed { Vec::new() } else { crate::browser::bodies_of_component(app, cid) };
        let is_visible = if placed {
            !app.session.occurrence_hidden(&first_path)
        } else {
            bodies.is_empty() || bodies.iter().any(|b| !app.session.visibility.hidden_bodies.contains(b))
        };

        let eye_size = vec2(14.0, 14.0);
        let eye_hit_rect = Rect::from_center_size(pos2(row_rect.right() - 15.0, row_rect.center().y), vec2(22.0, ROW_HEIGHT));
        let eye_icon_rect = Rect::from_center_size(eye_hit_rect.center(), eye_size);

        let resp = ui.interact(row_rect, ui.scope_id().with(("comp_pinned_row", cid)), Sense::click());
        let eye_resp = ui.interact(eye_hit_rect, ui.scope_id().with(("comp_pinned_eye", cid)), Sense::click());

        let toggle_visibility = |app: &mut SolveApp| {
            if cid != 0 && !first_path.is_empty() {
                let _ = app.run("browser.visibility", serde_json::json!({ "visible": !is_visible, "paths": [first_path.clone()] }));
            } else if !bodies.is_empty() {
                let _ = app.run("browser.visibility", serde_json::json!({ "items": bodies.clone(), "visible": !is_visible }));
            }
        };

        if eye_resp.clicked() {
            toggle_visibility(app);
        } else if app.preferences.timeline_2d_component_activation && resp.clicked() && !is_active {
            let _ = app.run("component.activate", serde_json::json!({ "component": cid }));
        }

        if eye_resp.hovered() || (resp.hovered() && app.preferences.timeline_2d_component_activation && !is_active) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let eye_tip = if is_visible { tr!("ui.hide") } else { tr!("ui.show") };
        let _eye_resp = eye_resp.on_hover_text(eye_tip);

        let tip = if is_active {
            format!("{name} (Active Component)")
        } else if app.preferences.timeline_2d_component_activation {
            format!("Click to activate component {name}")
        } else {
            name.to_string()
        };
        let resp = resp.on_hover_text(tip);

        // Right-click context menu for component row (Rename Component, Show/Hide)
        let menu_pos = resp.interact_pointer_pos().unwrap_or(row_rect.left_bottom());
        let can_toggle_vis = (cid != 0 && !first_path.is_empty()) || !bodies.is_empty();
        let items = [
            crate::ui_kit::Item::action("rename", solidcraft_ui_text::tr_label("Rename Component"), "rename"),
            crate::ui_kit::Item::action("visibility", solidcraft_ui_text::tr_label("Show/Hide"), if is_visible { "eye" } else { "suppress" })
                .on_if(can_toggle_vis),
        ];
        if let Some(picked) = Menu::context_items(&resp, &items) {
            match picked.id.as_str() {
                "rename" => crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::Component(cid), menu_pos),
                "visibility" => toggle_visibility(app),
                _ => {}
            }
        }

        // Active / Hover row background
        if is_active {
            row_p.rect_filled(row_rect, 0.0, t.accent.gamma_multiply(0.10));
            // 3px cyan left highlight strip
            row_p.rect_filled(Rect::from_min_size(row_rect.left_top(), vec2(3.0, ROW_HEIGHT)), 0.0, t.accent);
        } else if (resp.hovered() && app.preferences.timeline_2d_component_activation)
            || eye_hit_rect.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(pos2(-100.0, -100.0)))
        {
            row_p.rect_filled(row_rect, 0.0, t.hover);
        }

        // Bottom divider line
        let bottom_line_color = if is_active { t.accent.gamma_multiply(0.25) } else { t.border.gamma_multiply(0.25) };
        row_p.line_segment([row_rect.left_bottom(), row_rect.right_bottom()], Stroke::new(1.0, bottom_line_color));

        // Activation radio indicator (matches SolidCraft browser tree activation radio: empty circle when inactive, centered dot when active)
        let dot_pos = pos2(row_rect.left() + 15.0, row_rect.center().y);
        let radio_stroke_color = if is_active {
            t.accent
        } else if resp.hovered() && app.preferences.timeline_2d_component_activation {
            t.text
        } else {
            t.text_dim
        };
        row_p.circle_stroke(dot_pos, 5.0, Stroke::new(1.2, radio_stroke_color));
        if is_active {
            row_p.circle_filled(dot_pos, 2.8, t.accent);
        }

        // Component name (truncated before the trailing eye icon)
        let text_color = if !is_visible {
            t.text_dim.gamma_multiply(0.55)
        } else if is_active || (resp.hovered() && app.preferences.timeline_2d_component_activation) {
            t.text
        } else {
            t.text_dim
        };
        let text_left = row_rect.left() + 27.0;
        let max_text_width = (eye_hit_rect.left() - 4.0 - text_left).max(10.0);
        let mut job = egui::text::LayoutJob::simple(name.to_string(), FontId::proportional(t.font_small), text_color, max_text_width);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('\u{2026}');
        let galley = row_p.layout_job(job);
        row_p.galley(pos2(text_left, row_rect.center().y - galley.size().y / 2.0), galley, text_color);

        // Trailing eye icon (matches Browser tree row eye)
        let eye_hovered = ui.input(|i| i.pointer.hover_pos()).is_some_and(|pos| eye_hit_rect.contains(pos));
        let eye_opacity = if eye_hovered {
            1.0
        } else if is_visible {
            0.85
        } else {
            0.4
        };
        crate::icons::paint_icon(&row_p, eye_icon_rect, if is_visible { "eye" } else { "suppress" }, eye_opacity);
    }
}

/// Helper: paints an individual action chip on the timeline grid.
fn paint_action_chip(
    p: &egui::Painter,
    rect: Rect,
    f: &Feature,
    status: Option<crate::ui_kit::Status>,
    is_active: bool,
    is_selected: bool,
    is_prereq: bool,
    is_dependent: bool,
    is_suppressed: bool,
    prereq_color: egui::Color32,
    dependent_color: egui::Color32,
    accent: solidcraft_theme::TabAccent,
    t: &Tokens,
) {
    // A feature in error is marked as in the Browser and the history bar (#23390): the error
    // fill and edge, and the error or warning icon in the top-right corner.
    let error = status == Some(crate::ui_kit::Status::Error);
    let stroke_color = if error {
        t.form_error
    } else if is_selected {
        if is_active { t.text } else { t.text_dim }
    } else if is_prereq {
        if is_active { prereq_color } else { t.text_dim }
    } else if is_dependent {
        if is_active { dependent_color } else { t.border }
    } else if is_suppressed || is_active {
        t.border
    } else {
        t.border.gamma_multiply(0.5)
    };

    let bg_color = if error {
        t.form_error_fill
    } else if is_selected {
        if is_active { accent.soft } else { t.panel }
    } else if is_suppressed {
        t.panel.gamma_multiply(0.7)
    } else if is_active {
        t.timeline_item
    } else {
        t.panel
    };

    let stroke_width = if error || is_selected || is_prereq || is_dependent { 1.5 } else { 1.0 };
    p.rect_filled(rect, 4.0, bg_color);
    if is_suppressed {
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        p.extend(egui::Shape::dashed_line(&corners, Stroke::new(stroke_width, stroke_color), 4.0, 3.0));
    } else {
        p.rect_stroke(rect, 4.0, Stroke::new(stroke_width, stroke_color), StrokeKind::Inside);
    }

    // Master SVG icon from assets/icons/ui/design/svg
    let icon = crate::timeline::icon_of(&f.kind);
    let icon_rect = Rect::from_center_size(rect.center(), vec2(20.0, 20.0));
    let feat_accent = crate::workspace::feature_icon_accent(f.kind.type_name(), icon);
    if is_suppressed {
        // Base feature icon shines through underneath
        if is_active {
            crate::icons::paint_accented(p, icon_rect, icon, feat_accent, 0.55);
        } else {
            crate::icons::paint_greyscale(p, icon_rect, icon, feat_accent, 0.55);
        }
        // Slashed eye overlay symbol at 50% opacity as requested
        crate::icons::paint_icon(p, icon_rect, "suppress", 0.5);
    } else if is_active {
        crate::icons::paint_accented(p, icon_rect, icon, feat_accent, 1.0);
    } else {
        crate::icons::paint_greyscale(p, icon_rect, icon, feat_accent, 1.0);
    }
    if let Some(status) = status {
        let side = t.space_10;
        let mark = Rect::from_min_size(rect.right_top() - vec2(side, 0.0), vec2(side, side));
        crate::icons::paint_icon(p, mark, if status == crate::ui_kit::Status::Error { "error" } else { "warning" }, 1.0);
    }
}

/// Helper: calculates the fitted/truncated group banner title and whether it was truncated.
pub fn fit_group_banner_title(
    p: &egui::Painter,
    grp_name: &str,
    member_count: usize,
    max_title_width: f32,
    font: FontId,
    text_color: egui::Color32,
) -> (String, bool) {
    let full_title = format!("{grp_name} ({member_count})");
    let full_w = p.layout_no_wrap(full_title.clone(), font.clone(), text_color).size().x;

    if full_w <= max_title_width {
        (full_title, false)
    } else {
        let count_suffix = format!(" ({member_count})");
        let suffix_with_ellipsis = format!("…{count_suffix}");
        let suffix_w = p.layout_no_wrap(suffix_with_ellipsis.clone(), font.clone(), text_color).size().x;

        if suffix_w <= max_title_width {
            let mut best = suffix_with_ellipsis;
            let chars: Vec<char> = grp_name.chars().collect();
            for len in (1..chars.len()).rev() {
                let prefix: String = chars[..len].iter().collect();
                let candidate = format!("{prefix}…{count_suffix}");
                if p.layout_no_wrap(candidate.clone(), font.clone(), text_color).size().x <= max_title_width {
                    best = candidate;
                    break;
                }
            }
            (best, true)
        } else {
            let mut best = String::new();
            let chars: Vec<char> = grp_name.chars().collect();
            for len in (1..chars.len()).rev() {
                let prefix: String = chars[..len].iter().collect();
                let candidate = format!("{prefix}…");
                if p.layout_no_wrap(candidate.clone(), font.clone(), text_color).size().x <= max_title_width {
                    best = candidate;
                    break;
                }
            }
            (best, true)
        }
    }
}

/// Helper: paints the virtual group chip spanning component tracks.
fn paint_virtual_group_chip(p: &egui::Painter, rect: Rect, group_name: &str, count: usize, is_active: bool, is_selected: bool, t: &Tokens) {
    let border_color = if is_selected { if is_active { t.text } else { t.text_dim } } else { if is_active { t.accent } else { t.border } };

    let bg_color = if is_active { t.timeline_item } else { t.panel };

    p.rect_filled(rect, 5.0, bg_color);
    p.rect_stroke(rect, 5.0, Stroke::new(if is_selected { 1.5 } else { 1.0 }, border_color), StrokeKind::Inside);

    // Integrated header cap (folder icon + expansion chevron indicator)
    let header_cap_rect = Rect::from_min_size(rect.left_top(), vec2(rect.width(), HEADER_T2_HEIGHT - 2.0));
    let cap_bg = if is_active { t.accent.gamma_multiply(0.25) } else { t.text_dim.gamma_multiply(0.2) };
    let cap_stroke = if is_active { t.accent.gamma_multiply(0.5) } else { t.border };
    let cap_rounding = egui::CornerRadius { nw: 4, ne: 4, sw: 2, se: 2 };
    p.rect_filled(header_cap_rect, cap_rounding, cap_bg);
    p.rect_stroke(header_cap_rect, cap_rounding, Stroke::new(1.0, cap_stroke), StrokeKind::Inside);

    // Folder icon
    let folder_rect = Rect::from_center_size(pos2(header_cap_rect.left() + 11.0, header_cap_rect.center().y), vec2(13.0, 13.0));
    if is_active {
        crate::icons::paint_icon(p, folder_rect, "folder", 1.0);
    } else {
        crate::icons::paint_greyscale(p, folder_rect, "folder", None, 1.0);
    }

    // Expansion chevron indicator
    let chev_c = pos2(header_cap_rect.right() - 8.0, header_cap_rect.center().y);
    let chev_col = if is_active { t.accent } else { t.text_dim };
    let s_chev = Stroke::new(1.2, chev_col);
    p.line_segment([pos2(chev_c.x - 2.0, chev_c.y - 3.0), pos2(chev_c.x + 1.5, chev_c.y)], s_chev);
    p.line_segment([pos2(chev_c.x + 1.5, chev_c.y), pos2(chev_c.x - 2.0, chev_c.y + 3.0)], s_chev);

    // Count badge
    let badge_rect = Rect::from_center_size(pos2(rect.center().x, rect.top() + HEADER_T2_HEIGHT + 14.0), vec2(18.0, 14.0));
    p.rect_filled(badge_rect, 3.0, if is_active { t.accent.gamma_multiply(0.2) } else { t.text_dim.gamma_multiply(0.15) });
    crate::ui_kit::paint_anchored(
        p,
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        count.to_string(),
        FontId::monospace(t.font_badge),
        if is_active { t.accent } else { t.text },
    );

    // Vertical 90-degree rotated title text
    let title_pos = pos2(rect.center().x, rect.top() + HEADER_T2_HEIGHT + 30.0);
    let title_color = if is_active { t.text } else { t.text_dim };
    let max_v_len = (rect.bottom() - (rect.top() + HEADER_T2_HEIGHT + 36.0)).max(0.0);
    let font = FontId::proportional(t.font_small);
    let full_w = p.layout_no_wrap(group_name.to_string(), font.clone(), title_color).size().x;
    let displayed_name = if full_w <= max_v_len {
        group_name.to_string()
    } else {
        let mut best = String::new();
        let chars: Vec<char> = group_name.chars().collect();
        for len in (1..chars.len()).rev() {
            let candidate = format!("{}…", chars[..len].iter().collect::<String>());
            if p.layout_no_wrap(candidate.clone(), font.clone(), title_color).size().x <= max_v_len {
                best = candidate;
                break;
            }
        }
        best
    };
    if !displayed_name.is_empty() {
        let p_chip = p.with_clip_rect(rect);
        let mut shape = egui::epaint::TextShape::new(title_pos, p_chip.layout_no_wrap(displayed_name, font, title_color), title_color);
        shape.angle = std::f32::consts::FRAC_PI_2;
        p_chip.add(shape);
    }
}

/// Helper: maps a feature ID to its visual column index on the 2D timeline grid.
fn feature_to_visual_col(columns: &[VisualColumn], fid: u64) -> Option<usize> {
    for (idx, col) in columns.iter().enumerate() {
        if col.feature_ids().contains(&fid) {
            return Some(idx);
        }
    }
    None
}

/// Helper: computes the visual corridor `(min_col, max_col)` in visual column indices
/// for the currently selected feature(s), taking into account folded groups.
fn compute_visual_corridor(columns: &[VisualColumn], dep_graph: &DependencyGraph, selected_features: &BTreeSet<u64>) -> Option<(usize, usize)> {
    if selected_features.is_empty() {
        return None;
    }

    let selected_vec: Vec<u64> = selected_features.iter().copied().collect();
    let min_curr = selected_vec.iter().filter_map(|&id| feature_to_visual_col(columns, id)).min()?;
    let max_curr = selected_vec.iter().filter_map(|&id| feature_to_visual_col(columns, id)).max()?;

    let max_prereq_col = selected_vec
        .iter()
        .filter_map(|id| dep_graph.all_prereqs.get(id))
        .flatten()
        .filter(|p| !selected_features.contains(p))
        .filter_map(|&p| feature_to_visual_col(columns, p))
        .max();

    let min_dependent_col = selected_vec
        .iter()
        .filter_map(|id| dep_graph.all_dependents.get(id))
        .flatten()
        .filter(|d| !selected_features.contains(d))
        .filter_map(|&d| feature_to_visual_col(columns, d))
        .min();

    let min_col = max_prereq_col.map(|c| c + 1).unwrap_or(0).min(min_curr);
    let max_col = min_dependent_col.map(|c| c.saturating_sub(1)).unwrap_or(columns.len().saturating_sub(1)).max(max_curr);

    Some((min_col, max_col))
}

/// Helper: paints the movable corridor background tint.
fn paint_movable_corridor_background(
    p: &egui::Painter,
    grid_origin_x: f32,
    scroll_x: f32,
    corridor_top: f32,
    corridor_bottom: f32,
    min_col: f32,
    max_col: f32,
    marker_visual_col: usize,
    t: &Tokens,
) {
    if corridor_bottom <= corridor_top {
        return;
    }

    let x_start = grid_origin_x + min_col * COL_WIDTH - scroll_x;
    let x_end = grid_origin_x + (max_col + 1.0) * COL_WIDTH - scroll_x;
    let marker_x = grid_origin_x + marker_visual_col as f32 * COL_WIDTH - scroll_x;

    if max_col < marker_visual_col as f32 {
        let rect = Rect::from_min_max(pos2(x_start, corridor_top), pos2(x_end, corridor_bottom));
        p.rect_filled(rect, 0.0, t.form_success.gamma_multiply(0.08));
    } else if min_col >= marker_visual_col as f32 {
        let rect = Rect::from_min_max(pos2(x_start, corridor_top), pos2(x_end, corridor_bottom));
        p.rect_filled(rect, 0.0, t.text_dim.gamma_multiply(0.08));
    } else {
        // Active segment (left of marker)
        let active_rect = Rect::from_min_max(pos2(x_start, corridor_top), pos2(marker_x, corridor_bottom));
        p.rect_filled(active_rect, 0.0, t.form_success.gamma_multiply(0.08));

        // Inactive segment (right of marker)
        let inactive_rect = Rect::from_min_max(pos2(marker_x, corridor_top), pos2(x_end, corridor_bottom));
        p.rect_filled(inactive_rect, 0.0, t.text_dim.gamma_multiply(0.08));
    }
}

/// Helper: paints the movable corridor boundary brackets [ ... ] on top of tracks and marker line.
fn paint_movable_corridor_brackets(
    p: &egui::Painter,
    grid_origin_x: f32,
    scroll_x: f32,
    bracket_top: f32,
    bracket_bottom: f32,
    min_col: f32,
    max_col: f32,
    marker_visual_col: usize,
    t: &Tokens,
) {
    if bracket_bottom <= bracket_top {
        return;
    }

    let x_start = grid_origin_x + min_col * COL_WIDTH - scroll_x;
    let x_end = grid_origin_x + (max_col + 1.0) * COL_WIDTH - scroll_x;
    let marker_x = grid_origin_x + marker_visual_col as f32 * COL_WIDTH - scroll_x;

    let (open_color, close_color) = if max_col < marker_visual_col as f32 {
        (t.form_success, t.form_success)
    } else if min_col >= marker_visual_col as f32 {
        (t.text_dim, t.text_dim)
    } else {
        (t.form_success, t.text_dim)
    };

    if x_start >= grid_origin_x - 1.0 {
        paint_bracket_open(p, x_start, grid_origin_x, bracket_top, bracket_bottom, open_color, Some(marker_x));
    }
    if x_end >= grid_origin_x {
        paint_bracket_close(p, x_end, bracket_top, bracket_bottom, close_color, Some(marker_x));
    }
}

/// Helper: paints both corridor background and brackets.
#[allow(dead_code)]
fn paint_movable_corridor(
    p: &egui::Painter,
    grid_origin_x: f32,
    scroll_x: f32,
    corridor_top: f32,
    corridor_bottom: f32,
    bracket_top: f32,
    bracket_bottom: f32,
    min_col: f32,
    max_col: f32,
    marker_visual_col: usize,
    t: &Tokens,
) {
    paint_movable_corridor_background(p, grid_origin_x, scroll_x, corridor_top, corridor_bottom, min_col, max_col, marker_visual_col, t);
    paint_movable_corridor_brackets(p, grid_origin_x, scroll_x, bracket_top, bracket_bottom, min_col, max_col, marker_visual_col, t);
}

/// Renders the opening bracket `[` of a movable corridor with smart inset when coincident with the rollback marker.
/// How far above its foot's bottom a marker's line ends: inside the cap and the arrowhead, so neither shows the line through its tip.
pub(crate) const MARKER_FOOT_OVERLAP: f32 = 3.0;

/// The foot of a rollback marker's line: a flat cap, or a down arrowhead when component rows
/// are out of sight below, so the hidden rows show at the marker and not only in a counter.
pub(crate) fn marker_foot(line_x: f32, line_bottom: f32, color: egui::Color32, more_below: bool) -> egui::Shape {
    if more_below {
        let points = vec![pos2(line_x - 6.0, line_bottom - 7.0), pos2(line_x + 6.0, line_bottom - 7.0), pos2(line_x, line_bottom)];
        egui::Shape::convex_polygon(points, color, Stroke::NONE)
    } else {
        let cap = Rect::from_min_size(pos2(line_x - 5.0, line_bottom - 4.0), vec2(10.0, 4.0));
        egui::Shape::rect_filled(cap, egui::CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, color)
    }
}

pub(crate) fn paint_bracket_open(p: &egui::Painter, x: f32, grid_origin_x: f32, top: f32, bottom: f32, color: egui::Color32, marker_x: Option<f32>) {
    let stroke = Stroke::new(2.0, color);

    // Inset from the pinned component layer's border seam if at the boundary
    let (mut bx, tick_len) = if (x - grid_origin_x).abs() <= 1.0 { (grid_origin_x + 1.5, 6.0) } else { (x, 7.0) };

    // Smart Inset: when coincident with the rollback marker, inset bracket 3px into the corridor
    // so both the bracket clasp and the marker line remain 100% visible side-by-side.
    if marker_x.is_some_and(|mx| (bx - mx).abs() <= 2.0) {
        bx += 3.0;
    }

    p.line_segment([pos2(bx + tick_len, top), pos2(bx, top)], stroke);
    p.line_segment([pos2(bx, top - stroke.width / 2.0), pos2(bx, bottom + stroke.width / 2.0)], stroke);
    p.line_segment([pos2(bx, bottom), pos2(bx + tick_len, bottom)], stroke);
}

/// Renders the closing bracket `]` of a movable corridor with smart inset when coincident with the rollback marker.
pub(crate) fn paint_bracket_close(p: &egui::Painter, x: f32, top: f32, bottom: f32, color: egui::Color32, marker_x: Option<f32>) {
    let stroke = Stroke::new(2.0, color);
    let tick_len = 7.0;

    // Smart Inset: when coincident with the rollback marker, inset bracket 3px into the corridor
    // so both the bracket clasp and the marker line remain 100% visible side-by-side.
    let bx = if marker_x.is_some_and(|mx| (x - mx).abs() <= 2.0) { x - 3.0 } else { x };

    p.line_segment([pos2(bx - tick_len, top), pos2(bx, top)], stroke);
    p.line_segment([pos2(bx, top - stroke.width / 2.0), pos2(bx, bottom + stroke.width / 2.0)], stroke);
    p.line_segment([pos2(bx, bottom), pos2(bx - tick_len, bottom)], stroke);
}

/// Paints a vertical dotted connector line between components affected by a multi-component feature.
fn paint_dotted_vertical_line(p: &egui::Painter, x: f32, y_start: f32, y_end: f32, color: egui::Color32, radius: f32) {
    let dot_spacing = 6.0;
    let mut y = y_start;
    while y <= y_end {
        p.circle_filled(pos2(x, y), radius, color);
        y += dot_spacing;
    }
}

/// The right-click menu of a feature chip, acting on `targets` (the selection, or the chip alone).
/// Find in Browser is the History menu's `ui.findBrowser`, so both find the same rows.
fn chip_menu_items(is_suppressed: bool, sel_count: usize, targets: &[u64]) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let mut items = vec![Item::action("edit", solidcraft_ui_text::tr_label("Edit Feature"), "edit")];
    if sel_count <= 1 {
        items.push(Item::action("rename", solidcraft_ui_text::tr_label("Rename"), "rename"));
    }
    let suppress_key = if is_suppressed { "timeline.unsuppress_features" } else { "timeline.suppress_features" };
    let suppress_icon = if is_suppressed { "eye" } else { "suppress" };
    let delete_label = match targets.len() {
        1 => solidcraft_ui_text::tr_label("Delete").to_string(),
        n => tr!("timeline.delete_many", count = &n.to_string()),
    };
    items.extend([
        Item::action("suppress", solidcraft_ui_text::tr_by_id(suppress_key), suppress_icon),
        Item::action("rollback", solidcraft_ui_text::tr_label("Roll History Marker Here"), "rollback"),
        Item::action("ui.findBrowser", solidcraft_ui_text::tr_label("Find in Browser"), "list").with(serde_json::json!({ "features": targets })),
        Item::sep(),
        Item::action("delete", &delete_label, "delete"),
    ]);
    items
}

/// Returns the sorted, deduplicated list of component IDs affected by a feature.
pub fn feature_affected_components(doc: &Document, model: Option<&Model>, f: &Feature) -> Vec<u64> {
    let before = model.map(|m| m.state_before(f.id));
    let after = model.and_then(|m| m.result(f.id));
    let states = before.as_ref().zip(after).map(|(a, b)| (a.bodies.as_slice(), b.state.bodies.as_slice()));
    let final_state = model.map(Model::state);
    affected_components(doc, f, states, before.as_deref(), final_state.as_deref())
}

#[cfg(test)]
thread_local! {
    pub(super) static FEATURES_CHECKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn affected_components(
    doc: &Document,
    f: &Feature,
    states: Option<(&[ModelBody], &[ModelBody])>,
    before_state: Option<&ModelState>,
    final_state: Option<&ModelState>,
) -> Vec<u64> {
    #[cfg(test)]
    FEATURES_CHECKED.with(|n| n.set(n.get() + 1));
    let mut comps = BTreeSet::new();
    comps.insert(f.component);

    // 1. If evaluation results exist in model, compare state before and after this feature
    if let Some((before, after)) = states {
        // Keep the first match, as ModelState::body does even in damaged states with repeated names.
        let after_by_name: HashMap<_, _> = after.iter().rev().map(|b| (b.name.as_str(), b)).collect();
        let before_names: HashSet<_> = before.iter().map(|b| b.name.as_str()).collect();
        for b_before in before {
            if let Some(b_after) = after_by_name.get(b_before.name.as_str()) {
                if b_before.geometry_key() != b_after.geometry_key() || b_before.component != b_after.component {
                    comps.insert(doc.model_body_component(b_before));
                    comps.insert(doc.model_body_component(b_after));
                }
            } else {
                comps.insert(doc.model_body_component(b_before));
            }
        }

        for b_after in after {
            if b_after.feature == f.id || !before_names.contains(b_after.name.as_str()) {
                comps.insert(doc.model_body_component(b_after));
            }
        }
    }

    // 2. Edge name references (e.g. F1:top|F4:side in fillets and chamfers)
    for name in &f.edge_names {
        for part in name.split(|c: char| !c.is_ascii_alphanumeric()) {
            if let Some(id_str) = part.strip_prefix('F')
                && let Ok(fid) = id_str.parse::<u64>()
                && let Some(feat) = doc.feature(fid)
            {
                comps.insert(feat.component);
            }
        }
    }

    let resolve_body = |b: &str| -> Option<u64> {
        let trimmed = b.trim();
        if trimmed.is_empty() || trimmed == "*" {
            return None;
        }
        if let Some(state) = final_state
            && let Some(mb) = state.bodies.iter().find(|body| body.name.trim() == trimmed)
        {
            return Some(doc.model_body_component(mb));
        }
        if let Some(&cid) = doc.body_components.get(trimmed) {
            return Some(cid);
        }
        for prev in &doc.features {
            if prev.body_names.iter().any(|bn| bn.trim() == trimmed) || prev.name.trim() == trimmed {
                return Some(prev.component);
            }
        }
        Some(doc.body_component(trimmed, f.id))
    };

    for p in &f.participants {
        if let Some(cid) = resolve_body(p) {
            comps.insert(cid);
        }
    }

    for fid in f.feature_body_ids() {
        if let Some(state) = before_state {
            for name in state.feature_body_names(fid.0) {
                if let Some(mb) = state.bodies.iter().find(|body| body.name == name) {
                    comps.insert(doc.model_body_component(mb));
                }
            }
        } else if states.is_none()
            && let Some(feat) = doc.feature(fid.0)
        {
            comps.insert(feat.component);
        }
    }

    match &f.kind {
        FeatureKind::Combine { target, tools, .. } => {
            if let Some(cid) = resolve_body(target.as_ref()) {
                comps.insert(cid);
            }
            for tool in tools {
                if let Some(cid) = resolve_body(tool.as_ref()) {
                    comps.insert(cid);
                }
            }
        }
        FeatureKind::BodyTransfer { from, to, bodies, .. } => {
            comps.insert(*from);
            comps.insert(*to);
            for b in bodies {
                if let Some(cid) = resolve_body(b.as_ref()) {
                    comps.insert(cid);
                }
            }
        }
        FeatureKind::Extrude { targets, .. }
        | FeatureKind::Revolve { targets, .. }
        | FeatureKind::Loft { targets, .. }
        | FeatureKind::Sweep { targets, .. }
        | FeatureKind::Emboss { targets, .. } => {
            for t in targets {
                if let Some(cid) = resolve_body(t.as_ref()) {
                    comps.insert(cid);
                }
            }
        }
        FeatureKind::Fillet { body, edges, .. } | FeatureKind::Chamfer { body, edges, .. } => {
            if let Some(b) = body
                && let Some(cid) = resolve_body(b.as_ref())
            {
                comps.insert(cid);
            }
            if let Some(state) = final_state
                && !edges.is_empty()
            {
                for (b, owner) in state.bodies.iter().zip(doc.model_body_components(state)) {
                    if !comps.contains(&owner) {
                        let mesh = b.mesh();
                        if edges.iter().any(|p| mesh.edges.iter().any(|e| e.windows(2).any(|w| p.0.dist_to_segment(w[0], w[1]) < 0.05))) {
                            comps.insert(owner);
                        }
                    }
                }
            }
        }
        FeatureKind::Split { body: b, .. } => {
            if let Some(cid) = resolve_body(b.as_ref()) {
                comps.insert(cid);
            }
        }
        FeatureKind::Move { bodies, .. }
        | FeatureKind::Scale { bodies, .. }
        | FeatureKind::Align { bodies, .. }
        | FeatureKind::Remove { bodies, .. } => {
            for b in bodies {
                if let Some(cid) = resolve_body(b.as_ref()) {
                    comps.insert(cid);
                }
            }
        }
        FeatureKind::BoundaryFill { tools, .. } => {
            for t in tools {
                if let Some(cid) = resolve_body(t.as_ref()) {
                    comps.insert(cid);
                }
            }
        }
        FeatureKind::Pattern { bodies, features, .. } => {
            for b in bodies {
                if let Some(cid) = resolve_body(b.as_ref()) {
                    comps.insert(cid);
                }
            }
            for &fid in features {
                if let Some(feat) = doc.feature(fid.0) {
                    comps.insert(feat.component);
                }
            }
        }
        FeatureKind::Mirror { bodies, features, placements, .. } => {
            for b in bodies {
                if let Some(cid) = resolve_body(b.as_ref()) {
                    comps.insert(cid);
                }
            }
            for &fid in features {
                if let Some(feat) = doc.feature(fid.0) {
                    comps.insert(feat.component);
                }
            }
            for path in placements {
                if let Some(&cid) = path.last() {
                    comps.insert(cid);
                }
            }
        }
        _ => {}
    }

    comps.into_iter().collect()
}

/// Chips and their connector occupy the rows between the first and last affected component.
fn occupied_rows<'a>(
    column: &VisualColumn,
    affected: impl Fn(&u64) -> Option<&'a [u64]>,
    component_ids: &[u64],
) -> Option<std::ops::RangeInclusive<usize>> {
    // The folded card covers its members. While their tracks are being discovered, keep
    // its column clear of dots instead of inferring a connector from incomplete data.
    if let VisualColumn::FoldedGroup { features, .. } = column
        && features.iter().any(|id| affected(id).is_none())
    {
        return Some(0..=component_ids.len().saturating_sub(1));
    }
    let mut rows = column.feature_ids().iter().filter_map(affected).flatten().filter_map(|cid| component_ids.iter().position(|id| id == cid));
    let Some(first) = rows.next() else {
        return matches!(column, VisualColumn::FoldedGroup { .. }).then_some(0..=0);
    };
    let (low, high) = rows.fold((first, first), |(low, high), i| (low.min(i), high.max(i)));
    Some(low..=high)
}

/// A 2D timeline chip's hover text: the feature's status as the 3D timeline says it (its error,
/// an import's summary, and its typed notes from their data in the user's language, decision 95;
/// [`crate::timeline::feature_status_tip`]), then whether it is suppressed and, `inactive`
/// steps after the marker, rolled back.
pub(crate) fn chip_tooltip(
    name: &str,
    ty: &str,
    res: Option<&solidcraft_engine::doc::FeatureResult>,
    suppressed: bool,
    inactive: Option<usize>,
) -> String {
    let mut tip = crate::timeline::feature_status_tip(name, ty, res).plain();
    if suppressed {
        tip.push_str("\nSuppressed (excluded from 3D solid geometry rebuild)");
    }
    if let Some(steps_after) = inactive {
        tip.push_str(&format!("\nInactive (rolled back, {steps_after} step(s) after marker)"));
    }
    tip
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decision 95: a 2D timeline chip's tooltip says a draft's typed notes as the 3D timeline
    /// does, in a translation that puts the tilt before the face, and keeps its suppressed and
    /// rolled-back lines after them.
    ///
    /// Test change (behaviour decision 262): the draft of 0° is one saved before it; a new one is refused.
    #[test]
    fn a_chip_tooltip_says_typed_draft_notes_in_a_reordering_translation() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        let walls = serde_json::json!([[0, 10, 10], [20, 10, 10]]);
        h.app.run("solid.draft", serde_json::json!({"faces": walls, "angle": "5 deg", "neutral": "XY"})).unwrap();
        let low = serde_json::json!([[0, 10, 0.5], [20, 10, 0.5]]);
        h.app.run("solid.draft", serde_json::json!({"faces": low, "angle": 3, "neutral": "XY"})).unwrap();
        // As a build on scx before behaviour decision 262 saved a draft of 0°.
        let mut file: serde_json::Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
        let draft = file["features"].as_array_mut().unwrap().last_mut().unwrap();
        draft["angle"] = serde_json::json!("0 deg");
        draft["from_pull"] = serde_json::json!(true);
        h.app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&file.to_string()).unwrap());
        let feature = h.app.session.doc.features.last().unwrap().clone();
        let result = h.app.session.model.result(feature.id).cloned().unwrap();
        let english = result.warning.clone().unwrap_or_default();
        assert_eq!(english.matches("drafted to 0°, so it now stands upright").count(), 2, "{english}");
        static REORDERED: solidcraft_ui_text::Catalog = solidcraft_ui_text::Catalog::new(
            "test-reordered",
            "Test",
            r#"{"timeline.feature_warning":"W: {message}","diagnostic.draft_straightened_face":"[{tilt}°] wall {face} upright","diagnostic.draft_straightened":"[{tilt}°] upright"}"#,
        );
        let _reordered = solidcraft_ui_text::scope_locale(solidcraft_ui_text::Locale::new(&REORDERED));
        let tip = chip_tooltip(&feature.name, feature.kind.type_name(), Some(&result), true, Some(2));
        // Each face said once from its data, the tilt before the face as this catalog orders
        // them, and none of the English left.
        assert_eq!(tip.matches("[5.000°] wall ").count(), 2, "{tip}");
        assert!(!tip.contains("drafted to 0°"), "{tip}");
        let faces: Vec<&str> = tip.split("[5.000°] wall ").skip(1).filter_map(|r| r.split(' ').next()).collect();
        assert_eq!(faces.len(), 2, "{tip}");
        assert_ne!(faces[0], faces[1], "{tip}");
        assert!(tip.ends_with("\nSuppressed (excluded from 3D solid geometry rebuild)\nInactive (rolled back, 2 step(s) after marker)"), "{tip}");
    }

    /// Decision 32 and 95 (PF6010): a 2D timeline chip's tooltip says a shell whose walls meet as
    /// the 3D timeline does, in a translation that puts the face before the wall, and keeps its
    /// rolled-back line after it.
    ///
    /// Test change (port, behaviour decision 98, APP-1): the face is said by its number counted
    /// from 1, `top + 1` (PF6010's first version said the note's index, `top`).
    #[test]
    fn a_chip_tooltip_says_a_shell_whose_walls_meet_in_a_reordering_translation() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length": 4, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("solid.shell", serde_json::json!({"faces": [[2, 30, 10]], "thickness": 2})).unwrap();
        let feature = h.app.session.doc.features.last().unwrap().clone();
        let result = h.app.session.model.result(feature.id).cloned().unwrap();
        let english = result.warning.clone().unwrap_or_default();
        assert_eq!(english.matches("Walls of 2 mm meet").count(), 1, "{english}");
        let notes = result.typed_notes.as_deref().map(Vec::as_slice).unwrap_or_default();
        let top = match notes {
            [solidcraft_engine::kernel::FeatureNote::ShellWallsMeet { openings, .. }] if openings.len() == 1 => openings[0],
            _ => panic!("{notes:?}"),
        };
        static REORDERED: solidcraft_ui_text::Catalog = solidcraft_ui_text::Catalog::new(
            "test-reordered",
            "Test",
            r#"{"timeline.feature_warning":"W: {message}","diagnostic.shell_walls_meet_open":"[face {faces} shut] {wall} mm walls meet"}"#,
        );
        let _reordered = solidcraft_ui_text::scope_locale(solidcraft_ui_text::Locale::new(&REORDERED));
        let tip = chip_tooltip(&feature.name, feature.kind.type_name(), Some(&result), false, Some(1));
        assert_eq!(tip.matches(&format!("[face {} shut] 2 mm walls meet", top + 1)).count(), 1, "{tip}");
        assert!(!tip.contains("Walls of"), "{tip}");
        assert!(tip.ends_with("\nInactive (rolled back, 1 step(s) after marker)"), "{tip}");
    }

    /// Behaviour decision 98 (APP-1): the tooltip numbers the face asked open from 1, checked on
    /// the input body: a 4 mm cube shelled 2 mm meets its walls whichever face is opened, so the
    /// note names that face; opened at the face with index 0 it says face 1, at another index k
    /// it says face k + 1, k being the face the pick lies on in the cube before the shell.
    #[test]
    fn a_chip_tooltip_numbers_the_face_asked_open_from_one() {
        static REORDERED: solidcraft_ui_text::Catalog = solidcraft_ui_text::Catalog::new(
            "test-reordered",
            "Test",
            r#"{"timeline.feature_warning":"W: {message}","diagnostic.shell_walls_meet_open":"[face {faces} shut] {wall} mm walls meet"}"#,
        );
        let centres = [[2.0, 2.0, 0.0], [2.0, 2.0, 4.0], [0.0, 2.0, 2.0], [4.0, 2.0, 2.0], [2.0, 0.0, 2.0], [2.0, 4.0, 2.0]];
        for want in [0, 1] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", serde_json::json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
            let at = {
                let state = h.app.session.model.state();
                let cube = &state.body("Block").unwrap().body;
                centres
                    .iter()
                    .copied()
                    .find(|c| cube.face_within(solidcraft_values::Vec3::new(c[0], c[1], c[2]), 1e-6).unwrap() == Some(want))
                    .unwrap()
            };
            h.app.run("solid.shell", serde_json::json!({"faces": [at], "thickness": 2})).unwrap();
            let feature = h.app.session.doc.features.last().unwrap().clone();
            let result = h.app.session.model.result(feature.id).cloned().unwrap();
            let notes = result.typed_notes.as_deref().map(Vec::as_slice).unwrap_or_default();
            assert!(
                matches!(notes, [solidcraft_engine::kernel::FeatureNote::ShellWallsMeet { openings, .. }] if openings == &[want]),
                "{want}: {notes:?}"
            );
            let _reordered = solidcraft_ui_text::scope_locale(solidcraft_ui_text::Locale::new(&REORDERED));
            let tip = chip_tooltip(&feature.name, feature.kind.type_name(), Some(&result), false, None);
            assert_eq!(tip.matches(&format!("[face {} shut] 2 mm walls meet", want + 1)).count(), 1, "{want}: {tip}");
            assert!(!tip.contains("[face 0 shut]"), "{tip}");
        }
    }

    /// #24710: a feature chip's menu has Find in Browser, the History menu's command, and it
    /// selects what the feature made.
    #[test]
    fn a_feature_chips_menu_finds_the_feature_in_the_browser() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let made = h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        assert!(made.is_ok(), "{made:?}");
        let feature = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        let items = chip_menu_items(false, 1, &[feature]);
        let find = items.iter().find(|item| item.id == "ui.findBrowser").unwrap();
        crate::context_menu::run_item(&mut h.app, find, pos2(0.0, 0.0));
        h.frames(2);
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "Block".into() }]);
    }

    #[test]
    fn a_folded_column_keeps_dots_clear_until_all_its_tracks_are_known() {
        let col = VisualColumn::FoldedGroup { group_id: ObjectId::numbered(1), features: vec![2, 3] };
        let rows = [0, 10, 20, 30];
        assert_eq!(occupied_rows(&col, |&id| (id == 2).then_some(&[10][..]), &rows), Some(0..=3));
        assert_eq!(occupied_rows(&col, |&id| Some(if id == 2 { &[10] } else { &[30] }), &rows), Some(1..=3));
    }

    #[test]
    fn feature_body_refs_report_upstream_components_even_without_model_states() {
        let mut s = solidcraft_engine_app::session();
        let comp = s.execute("component.create", &serde_json::json!({"name": "Sub", "activate": true})).unwrap()["component"].as_u64().unwrap();
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "body_name": "SubBox", "name": "SubMaker"})).unwrap();
        s.execute("component.activate", &serde_json::json!({"component": 0})).unwrap();
        s.execute("solid.move", &serde_json::json!({"body_features": ["SubMaker"], "translate": [5, 0, 0], "name": "RootMove"})).unwrap();
        let mv = s.doc.find_feature("RootMove").unwrap();
        let comps = affected_components(&s.doc, mv, None, None, None);
        assert!(comps.contains(&0), "includes feature's own component: {comps:?}");
        assert!(comps.contains(&comp), "includes component of referenced body_features: {comps:?}");
    }

    #[test]
    fn feature_body_refs_keep_historical_component_before_later_body_transfer() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "body_name": "RootBox", "name": "BoxMaker"})).unwrap();
        s.execute("solid.move", &serde_json::json!({"body_features": ["BoxMaker"], "translate": [5, 0, 0], "name": "RootMove"})).unwrap();
        let comp = s.execute("component.from_bodies", &serde_json::json!({"bodies": ["RootBox"], "name": "LaterComp"})).unwrap()["components"][0]
            ["component"]
            .as_u64()
            .unwrap();
        let mv = s.doc.find_feature("RootMove").unwrap();
        let comps = feature_affected_components(&s.doc, Some(&s.model), mv);
        assert_eq!(comps, vec![0], "earlier Move must stay on root track, not later transfer target {comp}: {comps:?}");
    }

    /// #24364: a folder moved into another belongs to it. Folded, the outer folder is one card
    /// holding the nested folder's features too, as in the 1D timeline, not two cards side by side.
    #[test]
    fn a_folded_folder_holds_the_features_of_the_folder_nested_in_it() {
        let g = ObjectId::numbered;
        let (buttons, import) = (g(1), g(2));
        let groups = vec![
            solidcraft_engine::doc::TimelineGroup { id: buttons, name: "buttons".into(), parent: None, features: vec![5, 6, 7, 8], joints: vec![] },
            solidcraft_engine::doc::TimelineGroup {
                id: import,
                name: "import".into(),
                parent: Some(buttons),
                features: vec![1, 2, 3, 4],
                joints: vec![],
            },
        ];
        let features = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let shown = |folded: &[ObjectId]| -> Vec<(Option<ObjectId>, bool, Vec<u64>)> {
            visual_columns_for(&features, &groups, &folded.iter().copied().collect())
                .iter()
                .map(|col| match col {
                    VisualColumn::FoldedGroup { group_id, features } => (Some(*group_id), true, features.clone()),
                    VisualColumn::Features { features, open_group, .. } => (*open_group, false, features.clone()),
                })
                .collect()
        };
        let one_card = vec![(Some(buttons), true, vec![1, 2, 3, 4, 5, 6, 7, 8]), (None, false, vec![9])];
        assert_eq!(shown(&[buttons, import]), one_card, "both folded: one card for the outer folder");
        assert_eq!(shown(&[buttons]), one_card, "the outer folder folded hides the open folder inside it");

        let mut inner_folded = vec![(Some(import), true, vec![1, 2, 3, 4])];
        inner_folded.extend((5..=8).map(|id| (Some(buttons), false, vec![id])));
        inner_folded.push((None, false, vec![9]));
        assert_eq!(shown(&[import]), inner_folded, "the outer folder open shows the nested folder's card inside it");

        let folder_of = |id: u64| match id {
            1..=4 => Some(import),
            5..=8 => Some(buttons),
            _ => None,
        };
        let open: Vec<_> = features.iter().map(|&id| (folder_of(id), false, vec![id])).collect();
        assert_eq!(shown(&[]), open, "both open: each column names its innermost folder");
    }
}
