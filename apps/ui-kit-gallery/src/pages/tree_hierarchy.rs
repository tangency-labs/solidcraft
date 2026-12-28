//! Hierarchical tree table reference: shared geometry (`TreeMetrics`), chevron-to-trunk alignment,
//! multi-level continuation lines, draft row connectors (`Dotted` vs `SubduedSolid`), and fixed
//! leading-control slots.

use super::{Group, Page};
use crate::{Demo, disabled, state};
use egui::{Align, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;
use ui_kit::BackingTooltipExt as _;

pub const TREE_HIERARCHY: Page = Page {
    id: "tree-hierarchy",
    title: "Tree hierarchy",
    group: Group::Tables,
    items: &[
        "TreeBand",
        "TreeMetrics",
        "TreeRowSpec",
        "TreeRowLayout",
        "TreeRowState",
        "TreeConnectorStyle",
        "tree_row_layout",
        "paint_tree_connector",
    ],
    what: "Domain-agnostic hierarchical tree bands and rows built on one shared geometry (`TreeMetrics`). Disclosure chevrons and child branch trunks align to 0 pt, connector arms leave a tight 8 pt gap before labels, optional leading controls reserve a fixed slot so labels never jump, and inline draft rows use calm dotted connectors while keeping ancestor trunks solid.",
    usage: r#"
let columns = [ui_kit::Column::new("Item", 1.0).flex()];
ui_kit::table_custom(ui, "workspace_tree", &columns, "Empty", |ui, table| {
    table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: "core", label: "Core Services", count: 2, show_count: true,
            depth: 0, continuing_levels: &[], icon: "folder", colour_bar: None,
            preserve_case: true, trailing_width: 64.0, tip: None,
        },
        &mut open,
        |ui| { ui_kit::button(ui, "+ Add", ui_kit::Button::Small); },
    );
    if open {
        let spec = ui_kit::TreeRowSpec { depth: 0, is_last_child: false, ..Default::default() };
        table.tree_item_row(ui, "gateway", &spec, selected, |ui, _layout| {
            ui_kit::text(ui, "http_gateway", ui_kit::Text::Cell);
        });
        let draft = ui_kit::TreeRowSpec {
            depth: 0, is_last_child: true, state: ui_kit::TreeRowState::Draft, ..Default::default()
        };
        table.tree_item_row(ui, "draft", &draft, false, |ui, _layout| {
            ui_kit::cell_editor(ui, ui.scope_id().with("draft_name"), &mut name, "New item", false);
        });
    }
});
"#,
    dos: &[
        "Derive both group chevrons and row trunks from `TreeMetrics::from_tokens` so they align to 0 pt.",
        "Use `leading_slot_width: Some(w)` when rows host an optional star or status icon so labels never jump on hover.",
        "Use `TreeRowState::Draft` for uncommitted inline rows so dotted connectors distinguish drafts while ancestor trunks stay solid.",
    ],
    donts: &[
        "Don't isolate tree lines inside a separate fixed max-depth column ahead of the label column — it creates huge dead gaps at shallow depths.",
        "Don't animate draft connectors or highlight them with saturated accent colours.",
    ],
    demo: show_demo,
};

#[derive(Clone)]
struct TreeGalleryState {
    sec2_core: bool,
    sec2_caching: bool,
    sec2_plugins: bool,
    sec2_archive: bool,
    sec2_diag: bool,
    sec2_plugin_items: Vec<(String, String)>,
    deep_open: [bool; 7],
    draft_group_open: bool,
    draft_sub_open: bool,
    draft_active: bool,
    draft_style_idx: usize,
    draft_name: String,
    draft_value: String,
    draft_items: Vec<(String, String)>,
    selected_rows: Vec<bool>,
    pinned_rows: Vec<bool>,
}

impl Default for TreeGalleryState {
    fn default() -> Self {
        Self {
            sec2_core: true,
            sec2_caching: true,
            sec2_plugins: true,
            sec2_archive: false,
            sec2_diag: true,
            sec2_plugin_items: Vec::new(),
            deep_open: [true; 7],
            draft_group_open: true,
            draft_sub_open: true,
            draft_active: true,
            draft_style_idx: 0,
            draft_name: "retry_backoff".into(),
            draft_value: "250 ms".into(),
            draft_items: vec![("timeout_ms".into(), "4000 ms".into()), ("max_conns".into(), "64".into())],
            selected_rows: vec![false, true, true, false, false],
            pinned_rows: vec![true, false, true, false, false],
        }
    }
}

fn show_demo(ui: &mut Ui, d: &mut Demo) {
    let t = Tokens::get();
    let scene_id = egui::Id::unique("gallery_tree_scene");
    let mut scene = ui.ctx().data(|m| m.get_temp::<usize>(scene_id)).unwrap_or(0).min(5);
    let state_id = egui::Id::unique("gallery_tree_hierarchy_state");
    let mut st = ui.ctx().data(|m| m.get_temp::<TreeGalleryState>(state_id)).unwrap_or_default();

    ui.horizontal(|ui| {
        ui.label(RichText::new("View:").size(t.font_small).color(t.text_dim));
        ui.scope(|ui| {
            ui.set_width(ui.available_width().min(460.0));
            ui_kit::segmented(
                ui,
                &mut scene,
                &["All", "Spacing", "Hierarchy", "Deep (5L)", "Drafts", "States"],
                ui_kit::Segments { dense: true, ..Default::default() },
            );
        });
    });
    ui.add_space(t.space_8);

    if scene == 0 || scene == 1 {
        section_spacing_comparison(ui);
    }
    if scene == 0 || scene == 2 {
        section_mixed_hierarchy(ui, d, &mut st);
    }
    if scene == 0 || scene == 3 {
        section_deep_hierarchy(ui, &mut st);
    }
    if scene == 0 || scene == 4 {
        section_draft_connectors(ui, d, &mut st);
    }
    if scene == 0 || scene == 5 {
        section_row_states(ui, d, &mut st);
    }

    ui.ctx().data_mut(|m| {
        m.insert_temp(scene_id, scene);
        m.insert_temp(state_id, st);
    });
}

fn paint_row_label_and_meta(ui: &mut Ui, label: &str, meta: &str, dimmed: bool) {
    let t = Tokens::get();
    let full = ui.max_rect();
    let meta_font = egui::FontId::monospace(t.font_small);
    let meta_w = if meta.is_empty() {
        0.0
    } else {
        ui.painter().layout_no_wrap(meta.to_owned(), meta_font.clone(), t.form_dim).size().x.ceil() + t.space_12
    };
    let label_right = (full.right() - meta_w).max(full.left());
    let label_rect = Rect::from_min_max(full.min, pos2(label_right, full.bottom()));
    let ink = if !ui.is_enabled() || dimmed { t.form_dim } else { t.form_ink };
    let font = ui_kit::type_face::medium(t.font_label);
    let measured = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), ink).size().x;
    ui_kit::paint_text(ui, label_rect, label, font, ink, false);
    if measured > label_rect.width() + 0.5 {
        let tip_resp = ui.interact(label_rect, ui.scope_id().with(("tip", label)), Sense::hover());
        let _ = tip_resp.backing_on_hover_text(label);
    }
    if !meta.is_empty() && meta_w > t.space_12 {
        let meta_rect = Rect::from_min_max(pos2(label_right + t.space_8, full.top()), full.max);
        let meta_ink = if ui.is_enabled() { t.form_dim } else { t.form_dim.gamma_multiply(0.5) };
        ui_kit::paint_text(ui, meta_rect, meta, meta_font, meta_ink, false);
    }
}

fn paint_gap_callout(ui: &Ui, x0: f32, x1: f32, y_center: f32, label: &str, warning: bool) {
    let t = Tokens::get();
    if x1 <= x0 + 2.0 {
        return;
    }
    let ink = if warning { t.form_error } else { t.form_primary };
    let fill = if warning { t.form_error.gamma_multiply(0.12) } else { t.form_primary.gamma_multiply(0.14) };
    let bar = Rect::from_min_max(pos2(x0, y_center - 5.0), pos2(x1, y_center + 5.0));
    ui.painter().rect_filled(bar, 2.0, fill);
    ui.painter().hline(x0..=x1, y_center, Stroke::new(1.0, ink.gamma_multiply(0.65)));
    if x1 - x0 >= 32.0 {
        ui.painter().text(bar.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::monospace(t.font_micro), ink);
    }
}

/// Section 1: Side-by-side / stacked before-vs-after spacing comparison showing the legacy
/// fixed-gutter dead gap (~44–58 pt) against the refined 8 pt `TreeMetrics` shared geometry.
fn section_spacing_comparison(ui: &mut Ui) {
    state(ui, "1. Spacing reference — legacy fixed-gutter dead gap vs refined 8 pt shared geometry", |ui| {
        let side_by_side = ui.available_width() >= 680.0;
        if side_by_side {
            ui.columns(2, |cols| {
                legacy_spacing_card(&mut cols[0]);
                refined_spacing_card(&mut cols[1]);
            });
        } else {
            legacy_spacing_card(ui);
            refined_spacing_card(ui);
        }
    });
}

fn paint_legacy_row(table: &mut ui_kit::Table<'_>, ui: &mut Ui, key: &str, name: &str, (depth, last, has_child): (usize, bool, bool)) {
    let t = Tokens::get();
    let mut name_text_left = 0.0_f32;
    let resp = table.row(ui, key, false, |row| {
        row.cell(|_| {});
        row.cell(|ui| {
            let inset = t.form_inset;
            let r = ui.max_rect();
            name_text_left = r.left() + inset;
            let text_rect = Rect::from_min_max(pos2(name_text_left, r.top()), r.max);
            ui_kit::paint_text(ui, text_rect, name, ui_kit::type_face::medium(t.font_label), t.form_ink, false);
        });
    });
    let row_rect = resp.rect;
    let table_left = row_rect.left() - t.space_4;
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let snap = |v: f32| ((v * ppp).floor() + 0.5) / ppp;
    let stroke = Stroke::new(1.25, t.form_dim.gamma_multiply(0.58));
    let origin = table_left + t.space_16 + t.space_2;
    let mid_y = snap(row_rect.center().y);
    let trunk_x = snap(origin + depth as f32 * t.space_14);
    let end_y = if !last || has_child { row_rect.bottom() } else { mid_y };
    let tick_end = trunk_x + 6.5;
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(row_rect));
    painter.vline(trunk_x, row_rect.top()..=end_y, stroke);
    painter.hline(trunk_x..=tick_end, mid_y, stroke);
    let dead_gap = (name_text_left - tick_end).max(0.0);
    paint_gap_callout(ui, tick_end + 1.0, name_text_left - 1.0, mid_y, &format!("{dead_gap:.0} pt"), true);
}

fn legacy_spacing_card(ui: &mut Ui) {
    let t = Tokens::get();
    ui.label(RichText::new("Legacy layout (fixed max-depth gutter + cell inset: 44–58 pt dead gap)").size(t.font_small).color(t.form_error));
    // Reproduces the legacy split: a fixed depth-scaled leading gutter column (54 pt at max depth 1)
    // + 8 pt column gap + 9 pt cell form_inset ahead of the label text.
    let columns = [ui_kit::Column::new("Pin", 0.0).icon_only().min_content_width(54.0), ui_kit::Column::new("Item", 1.0).flex()];
    ui_kit::table_custom(ui, "gallery_tree_legacy_ref", &columns, "Empty", |ui, table| {
        let mut open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "ws",
                label: "Workspace",
                count: 4,
                show_count: true,
                depth: 0,
                continuing_levels: &[],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut open,
            |_| {},
        );
        paint_legacy_row(table, ui, "l0", "config_timeout", (0, false, false));
        paint_legacy_row(table, ui, "l1", "max_retries", (0, true, true));
        let mut sub_open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "tel",
                label: "Telemetry",
                count: 2,
                show_count: true,
                depth: 1,
                continuing_levels: &[false],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut sub_open,
            |_| {},
        );
        paint_legacy_row(table, ui, "l2", "sample_rate", (1, false, false));
        paint_legacy_row(table, ui, "l3", "batch_size", (1, true, false));
    });
}

fn refined_spacing_card(ui: &mut Ui) {
    let t = Tokens::get();
    ui.label(RichText::new("Refined layout (TreeMetrics shared geometry: exact 8 pt gap at every depth)").size(t.font_small).color(t.form_primary));
    ui_kit::table_custom(ui, "gallery_tree_refined_ref", &[ui_kit::Column::new("Item", 1.0).flex()], "Empty", |ui, table| {
        let mut open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "ws",
                label: "Workspace",
                count: 4,
                show_count: true,
                depth: 0,
                continuing_levels: &[],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut open,
            |_| {},
        );
        for (key, name, meta, last, has_child) in
            [("r0", "config_timeout", "4000 ms", false, false), ("r1", "max_retries", "3", true, true)]
        {
            let spec = ui_kit::TreeRowSpec { depth: 0, is_last_child: last, has_child_below: has_child, ..Default::default() };
            let mut gap_span = None;
            let resp = table.tree_item_row(ui, key, &spec, false, |ui, layout| {
                gap_span = Some((layout.connector_end_x, layout.content_left));
                paint_row_label_and_meta(ui, name, meta, false);
            });
            if let Some((x0, x1)) = gap_span {
                paint_gap_callout(ui, x0, x1, resp.rect.center().y, "", false);
            }
        }
        let mut sub_open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "tel",
                label: "Telemetry",
                count: 2,
                show_count: true,
                depth: 1,
                continuing_levels: &[false],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut sub_open,
            |_| {},
        );
        for (key, name, meta, last) in [("r2", "sample_rate", "60 Hz", false), ("r3", "batch_size", "256", true)] {
            let spec = ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[false], is_last_child: last, ..Default::default() };
            let mut gap_span = None;
            let resp = table.tree_item_row(ui, key, &spec, false, |ui, layout| {
                gap_span = Some((layout.connector_end_x, layout.content_left));
                paint_row_label_and_meta(ui, name, meta, false);
            });
            if let Some((x0, x1)) = gap_span {
                paint_gap_callout(ui, x0, x1, resp.rect.center().y, "", false);
            }
        }
    });
}

/// Section 2: Mixed expanded/collapsed hierarchy, empty groups, count pills, folder icons,
/// optional colour bar, and trailing actions excluded from collapse toggles.
fn section_mixed_hierarchy(ui: &mut Ui, d: &mut Demo, st: &mut TreeGalleryState) {
    let t = Tokens::get();
    state(ui, "2. Mixed hierarchy — expanded/collapsed groups, empty groups, count pills, icons & trailing actions", |ui| {
        let mut add_plugin = false;
        let mut core_add_clicked = false;
        ui_kit::table_custom(ui, "gallery_tree_mixed", &[ui_kit::Column::new("Service", 1.0).flex()], "No services", |ui, table| {
            // Group 1: Core Services (expanded, nested subgroup, trailing action).
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "core",
                    label: "Core Services",
                    count: 4,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 72.0,
                    tip: Some("Core Services · 4 items · 1 subgroup"),
                },
                &mut st.sec2_core,
                |ui| {
                    if ui_kit::button(ui, "+ Add", ui_kit::Button::Small).clicked() {
                        core_add_clicked = true;
                    }
                },
            );
            if st.sec2_core {
                table.tree_item_row(ui, "gw", &ui_kit::TreeRowSpec { depth: 0, ..Default::default() }, false, |ui, _| {
                    paint_row_label_and_meta(ui, "http_gateway", "running · :8080", false);
                });
                table.tree_item_row(
                    ui,
                    "auth",
                    &ui_kit::TreeRowSpec { depth: 0, is_last_child: true, has_child_below: true, ..Default::default() },
                    false,
                    |ui, _| {
                        paint_row_label_and_meta(ui, "auth_broker", "running · OIDC", false);
                    },
                );
                table.tree_group(
                    ui,
                    ui_kit::TreeBand {
                        key: "caching",
                        label: "Caching",
                        count: 2,
                        show_count: true,
                        depth: 1,
                        continuing_levels: &[false],
                        icon: "folder",
                        colour_bar: None,
                        preserve_case: true,
                        trailing_width: 0.0,
                        tip: Some("Core Services / Caching · 2 items"),
                    },
                    &mut st.sec2_caching,
                    |_| {},
                );
                if st.sec2_caching {
                    table.tree_item_row(
                        ui,
                        "ttl",
                        &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[false], ..Default::default() },
                        false,
                        |ui, _| {
                            paint_row_label_and_meta(ui, "edge_ttl", "300 s", false);
                        },
                    );
                    table.tree_item_row(
                        ui,
                        "lru",
                        &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[false], is_last_child: true, ..Default::default() },
                        false,
                        |ui, _| {
                            paint_row_label_and_meta(ui, "lru_capacity", "512 MB", false);
                        },
                    );
                }
            }

            // Group 2: Empty group (count 0, expanded to demonstrate clean empty-group presentation).
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "plugins",
                    label: "Plugins",
                    count: st.sec2_plugin_items.len(),
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 72.0,
                    tip: Some("Plugins · click + Add to populate"),
                },
                &mut st.sec2_plugins,
                |ui| {
                    if ui_kit::button(ui, "+ Add", ui_kit::Button::Small).clicked() {
                        add_plugin = true;
                    }
                },
            );
            if st.sec2_plugins {
                if st.sec2_plugin_items.is_empty() {
                    table.tree_item_row(
                        ui,
                        "plugins_empty",
                        &ui_kit::TreeRowSpec {
                            depth: 0,
                            is_last_child: true,
                            connector_style: Some(ui_kit::TreeConnectorStyle::SubduedSolid),
                            ..Default::default()
                        },
                        false,
                        |ui, _| {
                            paint_row_label_and_meta(ui, "No plugins configured yet", "empty group", true);
                        },
                    );
                } else {
                    let total = st.sec2_plugin_items.len();
                    for (idx, (name, meta)) in st.sec2_plugin_items.iter().enumerate() {
                        table.tree_item_row(
                            ui,
                            ("plugin", idx),
                            &ui_kit::TreeRowSpec { depth: 0, is_last_child: idx + 1 == total, ..Default::default() },
                            false,
                            |ui, _| {
                                paint_row_label_and_meta(ui, name, meta, false);
                            },
                        );
                    }
                }
            }

            // Group 3: Collapsed group with count pill and stats tooltip.
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "archive",
                    label: "Archive",
                    count: 6,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: Some("Archive · 6 collapsed items"),
                },
                &mut st.sec2_archive,
                |_| {},
            );
            if st.sec2_archive {
                for (idx, (name, meta)) in [
                    ("legacy_v1_codec", "archived"),
                    ("legacy_v2_codec", "archived"),
                    ("compat_bridge", "archived"),
                    ("snapshot_2025_q3", "archived"),
                    ("snapshot_2025_q4", "archived"),
                    ("migration_log", "archived"),
                ]
                .into_iter()
                .enumerate()
                {
                    table.tree_item_row(
                        ui,
                        ("arch", idx),
                        &ui_kit::TreeRowSpec { depth: 0, is_last_child: idx == 5, ..Default::default() },
                        false,
                        |ui, _| {
                            paint_row_label_and_meta(ui, name, meta, true);
                        },
                    );
                }
            }

            // Group 4: Accent colour bar + uppercase section style (`preserve_case: false`).
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "diagnostics",
                    label: "Diagnostics",
                    count: 1,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: Some(t.accent),
                    preserve_case: false,
                    trailing_width: 0.0,
                    tip: Some("Diagnostics · accent colour bar"),
                },
                &mut st.sec2_diag,
                |_| {},
            );
            if st.sec2_diag {
                table.tree_item_row(ui, "diag0", &ui_kit::TreeRowSpec { depth: 0, is_last_child: true, ..Default::default() }, false, |ui, _| {
                    paint_row_label_and_meta(ui, "trace_export_interval", "15 s", false);
                });
            }
        });

        if core_add_clicked {
            d.said("clicked + Add in Core Services (group stayed open)");
        }
        if add_plugin {
            let next = st.sec2_plugin_items.len() + 1;
            let name = format!("plugin_hook_{next}");
            d.said(format!("added {name} to Plugins"));
            st.sec2_plugin_items.push((name, "enabled".into()));
            st.sec2_plugins = true;
        }
    });
}

/// Section 3: Deep 5-level multi-level hierarchy verifying continuous ancestor trunks (`│`),
/// intermediate branches (`├─`), and crisp last-child termination (`└─`).
fn section_deep_hierarchy(ui: &mut Ui, st: &mut TreeGalleryState) {
    state(ui, "3. Deep multi-level hierarchy (5 levels) — ancestor continuation lines & last-child termination", |ui| {
        ui_kit::table_custom(ui, "gallery_tree_deep", &[ui_kit::Column::new("Module", 1.0).flex()], "Empty", |ui, table| {
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "platform",
                    label: "Platform",
                    count: 5,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut st.deep_open[0],
                |_| {},
            );
            if !st.deep_open[0] {
                return;
            }
            table.tree_item_row(
                ui,
                "root_manifest",
                &ui_kit::TreeRowSpec { depth: 0, is_last_child: true, has_child_below: true, ..Default::default() },
                false,
                |ui, _| paint_row_label_and_meta(ui, "root_manifest", "depth 0 · trunk continues to Runtime", false),
            );

            // Level 1: Runtime (sibling Storage continues below -> continuing_levels = &[true])
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "runtime",
                    label: "Runtime",
                    count: 3,
                    show_count: true,
                    depth: 1,
                    continuing_levels: &[true],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut st.deep_open[1],
                |_| {},
            );
            if st.deep_open[1] {
                // Level 2: Scheduler (sibling Memory continues below -> &[true, true])
                table.tree_group(
                    ui,
                    ui_kit::TreeBand {
                        key: "scheduler",
                        label: "Scheduler",
                        count: 2,
                        show_count: true,
                        depth: 2,
                        continuing_levels: &[true, true],
                        icon: "folder",
                        colour_bar: None,
                        preserve_case: true,
                        trailing_width: 0.0,
                        tip: None,
                    },
                    &mut st.deep_open[2],
                    |_| {},
                );
                if st.deep_open[2] {
                    // Level 3: Workers (last under Scheduler -> &[true, true, false])
                    table.tree_group(
                        ui,
                        ui_kit::TreeBand {
                            key: "workers",
                            label: "Workers",
                            count: 2,
                            show_count: true,
                            depth: 3,
                            continuing_levels: &[true, true, false],
                            icon: "folder",
                            colour_bar: None,
                            preserve_case: true,
                            trailing_width: 0.0,
                            tip: None,
                        },
                        &mut st.deep_open[3],
                        |_| {},
                    );
                    if st.deep_open[3] {
                        // Level 4: ThreadPool (last under Workers -> &[true, true, false, false])
                        table.tree_group(
                            ui,
                            ui_kit::TreeBand {
                                key: "threadpool",
                                label: "ThreadPool",
                                count: 2,
                                show_count: true,
                                depth: 4,
                                continuing_levels: &[true, true, false, false],
                                icon: "folder",
                                colour_bar: None,
                                preserve_case: true,
                                trailing_width: 0.0,
                                tip: None,
                            },
                            &mut st.deep_open[4],
                            |_| {},
                        );
                        if st.deep_open[4] {
                            table.tree_item_row(
                                ui,
                                "pool_min",
                                &ui_kit::TreeRowSpec { depth: 4, ancestor_continuing: &[true, true, false, false], ..Default::default() },
                                false,
                                |ui, _| paint_row_label_and_meta(ui, "pool_min_threads", "4 · depth 4", false),
                            );
                            table.tree_item_row(
                                ui,
                                "pool_max",
                                &ui_kit::TreeRowSpec {
                                    depth: 4,
                                    ancestor_continuing: &[true, true, false, false],
                                    is_last_child: true,
                                    ..Default::default()
                                },
                                false,
                                |ui, _| paint_row_label_and_meta(ui, "pool_max_threads", "16 · last child terminates", false),
                            );
                        }
                    }
                }

                // Level 2 sibling: Memory (last under Runtime -> &[true, false])
                table.tree_group(
                    ui,
                    ui_kit::TreeBand {
                        key: "memory",
                        label: "Memory",
                        count: 1,
                        show_count: true,
                        depth: 2,
                        continuing_levels: &[true, false],
                        icon: "folder",
                        colour_bar: None,
                        preserve_case: true,
                        trailing_width: 0.0,
                        tip: None,
                    },
                    &mut st.deep_open[5],
                    |_| {},
                );
                if st.deep_open[5] {
                    table.tree_item_row(
                        ui,
                        "arena_chunk",
                        &ui_kit::TreeRowSpec { depth: 2, ancestor_continuing: &[true, false], is_last_child: true, ..Default::default() },
                        false,
                        |ui, _| paint_row_label_and_meta(ui, "arena_chunk_size", "64 KB · depth 2", false),
                    );
                }
            }

            // Level 1 sibling: Storage (last under Platform -> &[false])
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "storage",
                    label: "Storage",
                    count: 1,
                    show_count: true,
                    depth: 1,
                    continuing_levels: &[false],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut st.deep_open[6],
                |_| {},
            );
            if st.deep_open[6] {
                table.tree_item_row(
                    ui,
                    "wal_sync",
                    &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[false], is_last_child: true, ..Default::default() },
                    false,
                    |ui, _| paint_row_label_and_meta(ui, "wal_sync_mode", "fdatasync · depth 1", false),
                );
            }
        });
    });
}

/// Section 4: Interactive draft row lifecycle (+ Add draft / Commit -> solid / Cancel) AND
/// side-by-side comparison of `TreeConnectorStyle::Dotted` vs `TreeConnectorStyle::SubduedSolid`.
fn section_draft_connectors(ui: &mut Ui, d: &mut Demo, st: &mut TreeGalleryState) {
    let t = Tokens::get();
    state(ui, "4. Draft row connectors — interactive commit/cancel & Dotted vs Subdued Solid comparison", |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Interactive draft connector:").size(t.font_small).color(t.text_dim));
            ui.scope(|ui| {
                ui.set_width(240.0);
                ui_kit::segmented(
                    ui,
                    &mut st.draft_style_idx,
                    &["Dotted (default)", "Subdued solid"],
                    ui_kit::Segments { dense: true, ..Default::default() },
                );
            });
            if !st.draft_active && ui_kit::button(ui, "+ Add draft", ui_kit::Button::Small).clicked() {
                st.draft_active = true;
                st.draft_group_open = true;
                st.draft_sub_open = true;
                st.draft_name = format!("option_{}", st.draft_items.len() + 1);
                st.draft_value = "enabled".into();
                d.said("opened inline draft row");
            }
        });
        ui.add_space(t.space_4);

        let mut commit_draft = false;
        let mut cancel_draft = false;
        let mut open_draft = false;
        let style = if st.draft_style_idx == 0 { ui_kit::TreeConnectorStyle::Dotted } else { ui_kit::TreeConnectorStyle::SubduedSolid };

        ui_kit::table_custom(ui, "gallery_tree_draft_live", &[ui_kit::Column::new("Setting", 1.0).flex()], "Empty", |ui, table| {
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "cfg",
                    label: "Configuration",
                    count: st.draft_items.len() + 1,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut st.draft_group_open,
                |_| {},
            );
            if st.draft_group_open {
                table.tree_group(
                    ui,
                    ui_kit::TreeBand {
                        key: "env",
                        label: "Environment",
                        count: st.draft_items.len(),
                        show_count: true,
                        depth: 1,
                        continuing_levels: &[true],
                        icon: "folder",
                        colour_bar: None,
                        preserve_case: true,
                        trailing_width: 84.0,
                        tip: Some("Click + Draft to insert an uncommitted row"),
                    },
                    &mut st.draft_sub_open,
                    |ui| {
                        if ui_kit::button(ui, "+ Draft", ui_kit::Button::Small).clicked() {
                            open_draft = true;
                        }
                    },
                );
                if st.draft_sub_open {
                    let count = st.draft_items.len();
                    for (idx, (name, val)) in st.draft_items.iter().enumerate() {
                        let is_last = idx + 1 == count && !st.draft_active;
                        table.tree_item_row(
                            ui,
                            ("cfg_item", idx),
                            &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[true], is_last_child: is_last, ..Default::default() },
                            false,
                            |ui, _| paint_row_label_and_meta(ui, name, val, false),
                        );
                    }
                    if st.draft_active {
                        let draft_spec = ui_kit::TreeRowSpec {
                            depth: 1,
                            ancestor_continuing: &[true],
                            is_last_child: true,
                            state: ui_kit::TreeRowState::Draft,
                            connector_style: Some(style),
                            ..Default::default()
                        };
                        table.tree_item_row(ui, "active_draft", &draft_spec, false, |ui, layout| {
                            let avail = ui.available_width();
                            let actions_w = 136.0;
                            let editor_w = (avail - actions_w - t.space_8).clamp(48.0, 220.0);
                            let name_rect = Rect::from_min_size(
                                pos2(layout.draft_editor_left, ui.max_rect().top()),
                                vec2(editor_w, ui.max_rect().height()),
                            );
                            ui.scope_builder(UiBuilder::new().max_rect(name_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                                ui.set_clip_rect(ui.clip_rect().intersect(name_rect));
                                ui.spacing_mut().text_edit_width = name_rect.width();
                                let empty_name = st.draft_name.trim().is_empty();
                                let resp = ui_kit::cell_editor(
                                    ui,
                                    ui.make_persistent_id("gallery_tree_draft_editor"),
                                    &mut st.draft_name,
                                    "New key name",
                                    empty_name,
                                );
                                if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !st.draft_name.trim().is_empty() {
                                    commit_draft = true;
                                }
                                if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    cancel_draft = true;
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = t.space_4;
                                if ui_kit::button(ui, "Cancel", ui_kit::Button::Small).clicked() {
                                    cancel_draft = true;
                                }
                                let can_commit = !st.draft_name.trim().is_empty();
                                ui.add_enabled_ui(can_commit, |ui| {
                                    if ui_kit::button(ui, "Commit", ui_kit::Button::Small).clicked() {
                                        commit_draft = true;
                                    }
                                });
                            });
                        });
                    }
                }
                // Committed sibling group below proves ancestor line at depth 0 stays SOLID across the draft!
                let mut sibling_open = true;
                table.tree_group(
                    ui,
                    ui_kit::TreeBand {
                        key: "secrets",
                        label: "Credentials",
                        count: 1,
                        show_count: true,
                        depth: 1,
                        continuing_levels: &[false],
                        icon: "folder",
                        colour_bar: None,
                        preserve_case: true,
                        trailing_width: 0.0,
                        tip: None,
                    },
                    &mut sibling_open,
                    |_| {},
                );
                table.tree_item_row(
                    ui,
                    "cred0",
                    &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[false], is_last_child: true, ..Default::default() },
                    false,
                    |ui, _| paint_row_label_and_meta(ui, "token_issuer", "https://auth.local", false),
                );
            }
        });

        if open_draft {
            st.draft_active = true;
            st.draft_sub_open = true;
            if st.draft_name.trim().is_empty() {
                st.draft_name = format!("option_{}", st.draft_items.len() + 1);
            }
            d.said("opened inline draft row in Environment");
        }
        if commit_draft && !st.draft_name.trim().is_empty() {
            let name = st.draft_name.trim().to_owned();
            let val = if st.draft_value.trim().is_empty() { "default".into() } else { st.draft_value.trim().to_owned() };
            st.draft_items.push((name.clone(), val));
            st.draft_active = false;
            st.draft_name = format!("option_{}", st.draft_items.len() + 1);
            d.said(format!("committed {name} (connector promoted to solid)"));
        } else if cancel_draft {
            st.draft_active = false;
            d.said("cancelled draft row");
        }

        ui.add_space(t.space_8);
        let side_by_side = ui.available_width() >= 680.0;
        if side_by_side {
            ui.columns(2, |cols| {
                draft_style_specimen(
                    &mut cols[0],
                    "gallery_draft_cmp_dotted",
                    "Dotted (recommended default · 1.25 pt · 52% alpha)",
                    ui_kit::TreeConnectorStyle::Dotted,
                );
                draft_style_specimen(
                    &mut cols[1],
                    "gallery_draft_cmp_subdued",
                    "Subdued solid (alternative · 1.0 pt · 32% alpha)",
                    ui_kit::TreeConnectorStyle::SubduedSolid,
                );
            });
        } else {
            draft_style_specimen(
                ui,
                "gallery_draft_cmp_dotted",
                "Dotted (recommended default · 1.25 pt · 52% alpha)",
                ui_kit::TreeConnectorStyle::Dotted,
            );
            draft_style_specimen(
                ui,
                "gallery_draft_cmp_subdued",
                "Subdued solid (alternative · 1.0 pt · 32% alpha)",
                ui_kit::TreeConnectorStyle::SubduedSolid,
            );
        }
    });
}

fn draft_style_specimen(ui: &mut Ui, table_id: &str, heading: &str, style: ui_kit::TreeConnectorStyle) {
    let t = Tokens::get();
    ui.label(RichText::new(heading).size(t.font_small).color(t.text_dim));
    ui_kit::table_custom(ui, table_id, &[ui_kit::Column::new("Node", 1.0).flex()], "Empty", |ui, table| {
        let mut open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "proj",
                label: "Project",
                count: 2,
                show_count: true,
                depth: 0,
                continuing_levels: &[],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut open,
            |_| {},
        );
        let mut sub_open = true;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "mods",
                label: "Modules",
                count: 1,
                show_count: true,
                depth: 1,
                continuing_levels: &[true],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut sub_open,
            |_| {},
        );
        table.tree_item_row(
            ui,
            "committed",
            &ui_kit::TreeRowSpec { depth: 1, ancestor_continuing: &[true], ..Default::default() },
            false,
            |ui, _| paint_row_label_and_meta(ui, "core_router", "committed", false),
        );
        table.tree_item_row(
            ui,
            "draft",
            &ui_kit::TreeRowSpec {
                depth: 1,
                ancestor_continuing: &[true],
                is_last_child: true,
                state: ui_kit::TreeRowState::Draft,
                connector_style: Some(style),
                ..Default::default()
            },
            false,
            |ui, _| paint_row_label_and_meta(ui, "pending_module", "draft (ancestor solid)", true),
        );
        let mut assets_open = false;
        table.tree_group(
            ui,
            ui_kit::TreeBand {
                key: "assets",
                label: "Assets",
                count: 3,
                show_count: true,
                depth: 1,
                continuing_levels: &[false],
                icon: "folder",
                colour_bar: None,
                preserve_case: true,
                trailing_width: 0.0,
                tip: None,
            },
            &mut assets_open,
            |_| {},
        );
    });
}

fn leading_star_slot(ui: &mut Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, slot: Rect, pinned: bool, row_hot: bool) -> bool {
    let t = Tokens::get();
    let resp = ui.interact(slot, ui.scope_id().with(("lead_star", id_salt)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let show = pinned || row_hot || resp.hovered() || resp.has_focus();
    if show {
        if resp.hovered() {
            ui.painter().rect_filled(slot, t.control_radius, t.text.gamma_multiply(0.06));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(slot, t.control_radius, Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
        }
        let ink = if !ui.is_enabled() {
            t.form_dim.gamma_multiply(0.4)
        } else if pinned {
            t.form_primary
        } else {
            t.form_dim.gamma_multiply(0.65)
        };
        let icon_rect = Rect::from_center_size(slot.center(), vec2(t.space_12, t.space_12));
        ui_kit::icons::paint_ink(ui.painter(), icon_rect, "star", ink);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), pinned, "Pin item"));
    resp.backing_on_hover_text(if pinned { "Unpin item" } else { "Pin item" }).clicked()
}

/// Section 5: Contiguous multi-row selection bar, long ellipsized labels with hover tooltips,
/// fixed 18 pt leading-control slots (zero horizontal jump), and disabled appearance.
fn section_row_states(ui: &mut Ui, d: &mut Demo, st: &mut TreeGalleryState) {
    let items = [
        ("health_check", "200 OK"),
        ("metrics_ingest", "selected · 14.2k/s"),
        ("event_dispatcher", "selected · 8 workers"),
        ("telemetry.ingestion.pipeline.regional_failover_circuit_breaker_threshold_ms", "long label · elided"),
        ("audit_sink", "idle"),
    ];
    st.selected_rows.resize(items.len(), false);
    st.pinned_rows.resize(items.len(), false);

    state(ui, "5. Row states — contiguous selection, long ellipsized labels & fixed leading-control slots (hover to reveal star)", |ui| {
        let mut clicked_row = None;
        let mut toggled_pin = None;
        ui_kit::table_custom(ui, "gallery_tree_states", &[ui_kit::Column::new("Endpoint", 1.0).flex()], "Empty", |ui, table| {
            let mut open = true;
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "endpoints",
                    label: "Endpoints",
                    count: items.len(),
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut open,
                |_| {},
            );
            for (idx, (name, meta)) in items.iter().enumerate() {
                let selected = st.selected_rows[idx];
                let pinned = st.pinned_rows[idx];
                let spec = ui_kit::TreeRowSpec {
                    depth: 0,
                    is_last_child: idx + 1 == items.len(),
                    leading_slot_width: Some(18.0),
                    ..Default::default()
                };
                let mut pin_clicked = false;
                let resp = table.tree_item_row(ui, ("state_row", idx), &spec, selected, |ui, layout| {
                    if let Some(slot) = layout.leading_control_rect {
                        let row_rect = Rect::from_min_max(pos2(layout.origin_x, ui.max_rect().top()), ui.max_rect().max);
                        let row_hot = selected || ui.rect_contains_pointer(row_rect);
                        pin_clicked = leading_star_slot(ui, idx, slot, pinned, row_hot);
                    }
                    paint_row_label_and_meta(ui, name, meta, false);
                });
                if pin_clicked {
                    toggled_pin = Some(idx);
                } else if resp.clicked() {
                    clicked_row = Some((idx, ui.input(|i| i.modifiers.shift || i.modifiers.command)));
                }
            }
        });
        if let Some(idx) = toggled_pin {
            st.pinned_rows[idx] = !st.pinned_rows[idx];
            d.said(format!("{} {}", if st.pinned_rows[idx] { "pinned" } else { "unpinned" }, items[idx].0));
        } else if let Some((idx, multi)) = clicked_row {
            if !multi {
                st.selected_rows.fill(false);
            }
            st.selected_rows[idx] = !st.selected_rows[idx];
            d.said(format!("selected {}", items[idx].0));
        }
    });

    disabled(ui, |ui| {
        ui_kit::table_custom(ui, "gallery_tree_disabled", &[ui_kit::Column::new("Item", 1.0).flex()], "Empty", |ui, table| {
            let mut open = true;
            table.tree_group(
                ui,
                ui_kit::TreeBand {
                    key: "locked",
                    label: "Read-only Group",
                    count: 2,
                    show_count: true,
                    depth: 0,
                    continuing_levels: &[],
                    icon: "folder",
                    colour_bar: None,
                    preserve_case: true,
                    trailing_width: 0.0,
                    tip: None,
                },
                &mut open,
                |_| {},
            );
            table.tree_item_row(ui, "d0", &ui_kit::TreeRowSpec { depth: 0, ..Default::default() }, true, |ui, _| {
                paint_row_label_and_meta(ui, "committed_locked", "read-only", false);
            });
            table.tree_item_row(
                ui,
                "d1",
                &ui_kit::TreeRowSpec { depth: 0, is_last_child: true, state: ui_kit::TreeRowState::Draft, ..Default::default() },
                false,
                |ui, _| {
                    paint_row_label_and_meta(ui, "draft_locked", "disabled draft", true);
                },
            );
        });
    });
}
