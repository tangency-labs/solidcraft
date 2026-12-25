//! Feature groups in the 2D Timeline: the folded group's upright chip, the open group's header and
//! the tray behind its columns. They look and act as the 1D timeline's group chips do
//! (`timeline_folders`), and both keep one fold state.

use super::canvas::{COL_WIDTH, VisualColumn};
use super::state::Timeline2DState;
use crate::SolveApp;
use crate::ui_kit::{BackingTooltipExt, HistoryGroupChip, Item, Menu, Status};
use egui::{Painter, Rect, Sense, Ui, pos2};
use solidcraft_engine::doc::TimelineGroup;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_theme::TabAccent;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How far a tray and its header stay inside their outer columns.
const TRAY_INSET: f32 = 2.0;

/// The folded groups: as last chosen in any timeline, else open.
pub(super) fn folded(app: &SolveApp) -> BTreeSet<ObjectId> {
    app.session.doc.timeline_groups.iter().map(|g| g.id).filter(|id| !crate::timeline_folders::is_open(app, *id, true)).collect()
}

/// Where an open group shows, in visual columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OpenSpan {
    pub id: ObjectId,
    /// How many open groups it is in.
    pub depth: usize,
    pub first: usize,
    pub last: usize,
    /// The columns its headers cover: each run of its own columns, as a group inside it has a
    /// header or chip of its own there. Empty when it holds nothing but groups.
    pub heads: Vec<(usize, usize)>,
}

/// The open groups the columns are in, outer ones first.
pub(super) fn open_spans(columns: &[VisualColumn], groups: &[TimelineGroup]) -> Vec<OpenSpan> {
    let parent_of: HashMap<ObjectId, Option<ObjectId>> = groups.iter().map(|g| (g.id, g.parent)).collect();
    let mut spans: BTreeMap<ObjectId, OpenSpan> = BTreeMap::new();
    for (col, column) in columns.iter().enumerate() {
        let (own, innermost) = match column {
            VisualColumn::Features { open_group, .. } => (*open_group, *open_group),
            VisualColumn::FoldedGroup { group_id, .. } => (None, parent_of.get(group_id).copied().flatten()),
        };
        // A parent cycle in a damaged design cannot loop: no chain is longer than the groups.
        let chain: Vec<ObjectId> = std::iter::successors(innermost, |id| parent_of.get(id).copied().flatten()).take(groups.len()).collect();
        for (up, &id) in chain.iter().enumerate() {
            let depth = chain.len() - 1 - up;
            let span = spans.entry(id).or_insert(OpenSpan { id, depth, first: col, last: col, heads: vec![] });
            span.last = col;
            if own == Some(id) {
                match span.heads.last_mut() {
                    Some((_, end)) if *end + 1 == col => *end = col,
                    _ => span.heads.push((col, col)),
                }
            }
        }
    }
    let mut spans: Vec<OpenSpan> = spans.into_values().collect();
    spans.sort_by_key(|span| (span.depth, span.first));
    spans
}

/// Paints the open groups' trays from `top` to `bottom`; column 0 starts at `left`.
pub(super) fn paint_trays(p: &Painter, spans: &[OpenSpan], left: f32, top: f32, bottom: f32, accent: TabAccent) {
    for span in spans {
        let rect = Rect::from_min_max(
            pos2(left + span.first as f32 * COL_WIDTH + TRAY_INSET, top),
            pos2(left + (span.last + 1) as f32 * COL_WIDTH - TRAY_INSET, bottom),
        );
        if rect.intersects(p.clip_rect()) {
            p.add(crate::ui_kit::history_tray_2d(rect, span.depth, accent));
        }
    }
}

/// The header over columns `first` to `last` of an open group in `depth` others, between `top` and
/// `bottom`, kept in view while they scroll past `view`; `None` once they are out of it.
pub(super) fn header_rect((first, last): (usize, usize), depth: usize, left: f32, top: f32, bottom: f32, view: egui::Rangef) -> Option<Rect> {
    let inset = TRAY_INSET + depth as f32;
    let start = (left + first as f32 * COL_WIDTH).max(view.min) + inset;
    let end = (left + (last + 1) as f32 * COL_WIDTH).min(view.max) - inset;
    (end > start).then(|| Rect::from_min_max(pos2(start, top), pos2(end, bottom)))
}

/// Draws group `id` at `rect`, as its header while it is `open` and else as an upright chip. A
/// click folds or opens it, and its menu also renames, selects, ungroups or deletes it.
/// `part`: which of its headers this is. `features`: every feature in it, in timeline order.
#[allow(clippy::too_many_arguments)]
pub(super) fn group_chip(
    app: &mut SolveApp,
    ui: &mut Ui,
    p: &Painter,
    state: &mut Timeline2DState,
    rect: Rect,
    id: ObjectId,
    open: bool,
    part: usize,
    features: &[u64],
    component_names: &BTreeMap<u64, String>,
    accent: TabAccent,
) {
    let name = app.session.doc.timeline_groups.iter().find(|g| g.id == id).map_or_else(|| format!("Group {id}"), |g| g.name.clone());
    let starts_at = features.first().and_then(|first| app.session.doc.feature_index(*first));
    let dim = app.session.doc.marker.zip(starts_at).is_some_and(|(marker, start)| start >= marker);
    let (status, status_tip) = crate::timeline::worst_status(app, features);
    let chip = HistoryGroupChip {
        icon: crate::timeline::folder_kind_icon(app, id).unwrap_or("feature_group"),
        name: &name,
        count: features.len(),
        open,
        selected: app.tree.picked_timeline_groups.contains(&id) || (!open && features.iter().any(|id| state.is_selected(*id))),
        hovered: false,
        dim,
        error: status == Some(Status::Error),
        warning: status == Some(Status::Warning),
        accent,
    };
    let response = ui.interact(rect.intersect(p.clip_rect()), ui.scope_id().with(("group_2d", id, open, part)), Sense::click());
    crate::scenario::publish_handle(&format!("{}:{name}", if open { "group_pill" } else { "group_card" }), rect.center());
    if open {
        chip.paint_header(p, rect, response.hover_pos());
    } else {
        chip.paint_upright(p, rect, response.hover_pos());
    }

    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        let steps: Vec<(usize, &str, &str)> = features
            .iter()
            .filter_map(|id| {
                let index = app.session.doc.feature_index(*id)?;
                let f = app.session.doc.features.get(index)?;
                Some((index + 1, f.name.as_str(), component_names.get(&f.component).map_or("Component", String::as_str)))
            })
            .collect();
        let tip = Timeline2DState::format_group_tooltip(&name, &steps, !dim);
        response = match status_tip {
            // What failed first, then what the group holds.
            Some(mut why) => {
                why.tail = tip;
                response.backing_on_hover_status(&why)
            }
            None => response.backing_on_hover_text(tip),
        };
    }
    // Folding moves the group from under the pointer, so a double click's second click can land on
    // its other form: it must not undo the first.
    if response.clicked() && !response.double_clicked() {
        crate::timeline_folders::set_open(app, id, !open);
        state.group_clicked = true;
        ui.ctx().request_repaint();
    }
    group_menu(app, &response, state, id, open, features);
}

fn group_menu(app: &mut SolveApp, response: &egui::Response, state: &mut Timeline2DState, id: ObjectId, open: bool, features: &[u64]) {
    if !Menu::context_active(response) {
        return;
    }
    let items = [
        Item::action("fold", if open { tr!("ui.timeline_2d_close_group") } else { tr!("ui.timeline_2d_open_group") }, "list"),
        Item::action("rename", tr!("ui.timeline_2d_rename_group"), "rename"),
        Item::action("select", "Select Features", "select"),
        Item::sep(),
        Item::action("ungroup", tr!("ui.timeline_2d_delete_group_expand"), "feature_group"),
        Item::action("delete", tr!("ui.timeline_2d_delete_group_all"), "delete"),
    ];
    let Some(picked) = Menu::context_items(response, &items) else { return };
    match picked.id.as_str() {
        "fold" => crate::timeline_folders::set_open(app, id, !open),
        "rename" => {
            crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::TimelineGroup(id), response.rect.left_bottom());
        }
        "select" => {
            // Like a plain chip click, the group's features replace any Browser picks too.
            crate::browser::let_go_of_picks(app);
            app.tree.picked_timeline_groups.clear();
            state.selected_joints.clear();
            state.selected_features = features.iter().copied().collect();
        }
        "ungroup" => {
            app.tree.picked_timeline_groups.retain(|g| *g != id);
            let _ = app.run_heavy("timeline.ungroup", serde_json::json!({ "group": id }));
        }
        "delete" => {
            let contents = crate::timeline_left::folder_features(app, &[id]);
            crate::timeline::delete_folders(app, vec![id], contents);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A group in an open group has its own header, and the outer one has a header over its own
    /// columns on each side; the outer tray still reaches around both, also when the inner group is folded.
    #[test]
    fn an_open_groups_tray_holds_the_groups_in_it() {
        let (outer, inner) = (ObjectId::numbered(1), ObjectId::numbered(2));
        let group = |id, parent, features: &[u64]| TimelineGroup { id, name: String::new(), parent, features: features.to_vec(), joints: vec![] };
        let groups = [group(outer, None, &[2, 5]), group(inner, Some(outer), &[3, 4])];
        let feature = |id: u64, open_group| VisualColumn::Features { step_number: id as usize, features: vec![id], open_group };
        let span = |id, depth, first, last, heads: &[(usize, usize)]| OpenSpan { id, depth, first, last, heads: heads.to_vec() };

        let open = [feature(1, None), feature(2, Some(outer)), feature(3, Some(inner)), feature(4, Some(inner)), feature(5, Some(outer))];
        assert_eq!(open_spans(&open, &groups), [span(outer, 0, 1, 4, &[(1, 1), (4, 4)]), span(inner, 1, 2, 3, &[(2, 3)])]);

        let folded =
            [feature(1, None), feature(2, Some(outer)), VisualColumn::FoldedGroup { group_id: inner, features: vec![3, 4] }, feature(5, Some(outer))];
        assert_eq!(open_spans(&folded, &groups), [span(outer, 0, 1, 3, &[(1, 1), (3, 3)])]);
    }
}
