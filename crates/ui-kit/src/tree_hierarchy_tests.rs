//! Headless geometry, rendering, theme, and interaction tests for reusable hierarchical tree
//! components (`TreeBand`, `TreeMetrics`, `TreeRowSpec`, `TreeRowLayout`, `TreeRowState`,
//! `TreeConnectorStyle`, `tree_row_layout`, `paint_tree_connector`, `Table::tree_group`, and
//! `Table::tree_item_row`).

use crate::{
    Button, CardSurface, Column, Text, TreeBand, TreeConnectorStyle, TreeMetrics, TreeRowLayout, TreeRowSpec, TreeRowState, button,
    paint_tree_connector, scope, table_custom, test_support as harness, text, tree_row_layout,
};
use egui::{CornerRadius, Event, Pos2, RawInput, Rect, Shape, Stroke, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;
use std::cell::{Cell, RefCell};

fn painted_frame(ctx: &egui::Context, events: Vec<Event>, mut add: impl FnMut(&mut Ui)) -> egui::FullOutput {
    registry::clear_handles();
    harness::raw_frame(
        ctx,
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(720.0, 720.0))),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| {
            ui.set_width(560.0);
            scope(ui, &mut add);
        },
    )
}

fn collect_line_segments(output: &egui::FullOutput) -> Vec<([Pos2; 2], Stroke)> {
    let mut lines = Vec::new();
    for clipped in &output.shapes {
        harness::each_shape(&clipped.shape, &mut |shape| {
            if let Shape::LineSegment { points, stroke } = shape {
                lines.push((*points, *stroke));
            }
        });
    }
    lines
}

#[test]
fn connector_to_content_gap_is_8_pt_across_depths_without_leading_slot() {
    let t = Tokens::get();
    let metrics = TreeMetrics::from_tokens(&t);
    assert_eq!(metrics.origin_offset, t.space_16 + t.space_2);
    assert_eq!(metrics.origin_offset, 18.0);
    assert_eq!(metrics.indent_step, t.space_14);
    assert_eq!(metrics.connector_arm, t.space_8);
    assert_eq!(metrics.content_gap, t.space_8);
    assert_eq!(metrics.leading_gap, t.space_4);
    assert_eq!(metrics.max_visual_depth, 6);

    let table_left = 12.0;
    let row_rect = Rect::from_min_size(pos2(table_left + t.space_4, 40.0), vec2(420.0, 36.0));
    for depth in 0..=8 {
        let spec = TreeRowSpec { depth, ..Default::default() };
        let layout = tree_row_layout(table_left, row_rect, &spec);
        let visual_depth = depth.min(metrics.max_visual_depth);
        let expected_branch = table_left + 18.0 + visual_depth as f32 * 14.0;
        assert!((layout.origin_x - (table_left + 18.0)).abs() <= 0.001, "depth={depth}");
        assert!((layout.branch_x - expected_branch).abs() <= 0.001, "depth={depth}");
        assert!((layout.connector_end_x - (expected_branch + 8.0)).abs() <= 0.001, "depth={depth}");
        assert!(layout.leading_control_rect.is_none(), "depth={depth}");

        let gap = layout.content_left - layout.connector_end_x;
        assert!((gap - 8.0).abs() <= 0.001, "depth={depth}: expected 8.0 pt gap, got {gap}");
        assert!((6.0..=10.0).contains(&gap), "depth={depth}: gap {gap} outside 6..=10 pt target");
        assert_eq!(layout.draft_editor_left, layout.content_left, "depth={depth}");
        assert!((layout.available_content_width - (row_rect.right() - layout.content_left)).abs() <= 0.001, "depth={depth}");
    }

    // Hostile/degenerate leading_slot_width and narrow row widths never produce negative or NaN values.
    for hostile in [0.0, -12.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let spec = TreeRowSpec { depth: 2, leading_slot_width: Some(hostile), ..Default::default() };
        let layout = tree_row_layout(table_left, row_rect, &spec);
        assert!(layout.leading_control_rect.is_none(), "hostile={hostile}");
        assert!((layout.content_left - layout.connector_end_x - 8.0).abs() <= 0.001, "hostile={hostile}");
    }
    let tiny = Rect::from_min_size(pos2(table_left + t.space_4, 40.0), vec2(12.0, 36.0));
    let narrow_layout = tree_row_layout(table_left, tiny, &TreeRowSpec { depth: 4, ..Default::default() });
    assert_eq!(narrow_layout.available_content_width, 0.0);
}

#[test]
fn leading_control_slot_is_fixed_and_prevents_horizontal_label_jump() {
    let ctx = harness::context();
    let t = Tokens::get();
    let captured_row = Cell::new(Rect::NOTHING);
    let captured_layout = Cell::new(None::<TreeRowLayout>);

    let render = |hovered: bool, selected: bool| -> (TreeRowLayout, f32) {
        let events = if hovered { vec![Event::PointerMoved(captured_row.get().center())] } else { Vec::new() };
        let output = painted_frame(&ctx, events, |ui| {
            table_custom(ui, "leading_slot", &[Column::new("Item", 1.0).flex()], "Empty", |ui, table| {
                let spec = TreeRowSpec { depth: 1, ancestor_continuing: &[true], leading_slot_width: Some(18.0), ..Default::default() };
                let resp = table.tree_item_row(ui, "alpha", &spec, selected, |ui, layout| {
                    captured_layout.set(Some(*layout));
                    if let Some(slot) = layout.leading_control_rect
                        && (hovered || selected)
                    {
                        ui.painter().circle_filled(slot.center(), 4.0, t.form_primary);
                    }
                    text(ui, "alpha_item", Text::Cell);
                });
                captured_row.set(resp.rect);
            });
        });
        let label_x = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(txt) if txt.galley.job.text == "alpha_item" => Some(txt.pos.x),
                _ => None,
            })
            .expect("painted label alpha_item");
        (captured_layout.get().expect("layout captured"), label_x)
    };

    // Prime row rect, then sample all four interactive states.
    let (idle_layout, idle_x) = render(false, false);
    let row_rect = captured_row.get();
    let slot = idle_layout.leading_control_rect.expect("leading control slot reserved");
    assert!((slot.left() - idle_layout.connector_end_x - t.space_4).abs() <= 0.01);
    assert!((slot.width() - 18.0).abs() <= 0.01);
    assert!((slot.center().y - row_rect.center().y).abs() <= 0.01);
    assert!((idle_layout.content_left - slot.right() - t.space_4).abs() <= 0.01);
    assert_eq!(idle_layout.draft_editor_left, idle_layout.content_left);

    for (hovered, selected) in [(true, false), (false, true), (true, true)] {
        let (layout, label_x) = render(hovered, selected);
        assert_eq!(layout.leading_control_rect, idle_layout.leading_control_rect, "hovered={hovered} selected={selected}");
        assert!((layout.content_left - idle_layout.content_left).abs() <= 0.001, "hovered={hovered} selected={selected}");
        assert!((label_x - idle_x).abs() <= 0.01, "label jumped horizontally for hovered={hovered} selected={selected}: {idle_x} vs {label_x}");
    }
}

#[test]
fn tree_band_chevron_aligns_with_child_row_branch_x_across_depths() {
    let t = Tokens::get();
    let metrics = TreeMetrics::from_tokens(&t);
    for ppp in [1.0_f32, 1.25, 2.0] {
        let ctx = harness::context();
        ctx.set_pixels_per_point(ppp);
        let rows: RefCell<Vec<(usize, Rect, TreeRowLayout)>> = RefCell::new(Vec::new());
        let output = painted_frame(&ctx, vec![], |ui| {
            table_custom(ui, "align_check", &[Column::new("Name", 1.0).flex()], "Empty", |ui, table| {
                for depth in 0..=3 {
                    let continuing = vec![true; depth];
                    let mut open = true;
                    table.tree_group(
                        ui,
                        TreeBand {
                            key: &format!("g{depth}"),
                            label: &format!("Level {depth}"),
                            count: 1,
                            show_count: true,
                            depth,
                            continuing_levels: &continuing,
                            icon: "folder",
                            colour_bar: None,
                            preserve_case: true,
                            trailing_width: 0.0,
                            tip: None,
                        },
                        &mut open,
                        |_| {},
                    );
                    let spec = TreeRowSpec { depth, ancestor_continuing: &continuing, is_last_child: true, ..Default::default() };
                    let mut captured = None;
                    let resp = table.tree_item_row(ui, ("item", depth), &spec, false, |ui, layout| {
                        captured = Some(*layout);
                        text(ui, &format!("item_{depth}"), Text::Cell);
                    });
                    rows.borrow_mut().push((depth, resp.rect, captured.unwrap()));
                }
            });
        });

        let segments = collect_line_segments(&output);
        for (depth, row_rect, row_layout) in rows.borrow().iter() {
            let band_rect = registry::rect_of(&format!("dialog:table:align_check:group:g{depth}")).unwrap();
            let band_chevron_x = metrics.branch_x(band_rect.left(), *depth);
            assert!(
                (band_chevron_x - row_layout.branch_x).abs() <= 0.001,
                "ppp={ppp} depth={depth}: chevron_x={band_chevron_x} vs branch_x={}",
                row_layout.branch_x
            );
            let matching_stem = segments.iter().any(|(pts, _)| {
                let vertical = (pts[0].x - pts[1].x).abs() <= 0.01;
                let in_row = pts[0].y >= row_rect.top() - 0.5 && pts[1].y <= row_rect.bottom() + 0.5 && pts[1].y > pts[0].y + 2.0;
                vertical && in_row && (pts[0].x - band_chevron_x).abs() <= 0.5 / ppp + 0.05
            });
            assert!(matching_stem, "ppp={ppp} depth={depth}: missing vertical stem aligned to chevron_x={band_chevron_x}");
        }
    }
}

#[test]
fn last_child_termination_stops_at_mid_y_and_continues_when_siblings_or_children_follow() {
    let ctx = harness::context();
    let table_left = 10.0;
    let cases = [
        (0, false, false, true),  // non-last child -> continues to bottom
        (1, true, false, false),  // last child, no child below -> stops at mid_y
        (2, true, true, true),    // last direct child, subgroup below -> continues to bottom
        (3, false, true, true),   // non-last child, subgroup below -> continues to bottom
    ];
    let row_rects: Vec<Rect> = cases
        .iter()
        .map(|(i, ..)| Rect::from_min_size(pos2(table_left + 4.0, 20.0 + *i as f32 * 60.0), vec2(320.0, 36.0)))
        .collect();
    let mut layouts = Vec::new();
    let output = painted_frame(&ctx, vec![], |ui| {
        for (idx, (_, is_last_child, has_child_below, _)) in cases.iter().enumerate() {
            let spec = TreeRowSpec {
                depth: 1,
                ancestor_continuing: &[true],
                is_last_child: *is_last_child,
                has_child_below: *has_child_below,
                ..Default::default()
            };
            layouts.push(paint_tree_connector(ui, table_left, row_rects[idx], &spec));
        }
    });

    let segments = collect_line_segments(&output);
    for (idx, (_, is_last, has_child, expects_bottom)) in cases.iter().enumerate() {
        let rect = row_rects[idx];
        let layout = layouts[idx];
        let row_lines: Vec<_> =
            segments.iter().filter(|(pts, _)| pts[0].y >= rect.top() - 0.5 && pts[1].y <= rect.bottom() + 0.5).collect();

        // Ancestor trunk at depth 0 always spans the full row height.
        let ancestor = row_lines
            .iter()
            .find(|(pts, _)| (pts[0].x - pts[1].x).abs() <= 0.01 && (pts[0].x - layout.origin_x).abs() <= 1.0)
            .expect("ancestor continuation line");
        assert!((ancestor.0[0].y - rect.top()).abs() <= 0.5 && (ancestor.0[1].y - rect.bottom()).abs() <= 0.5, "case {idx}");

        // Own vertical stem at depth 1 terminates at mid_y only when is_last && !has_child.
        let stem = row_lines
            .iter()
            .find(|(pts, _)| (pts[0].x - pts[1].x).abs() <= 0.01 && (pts[0].x - layout.branch_x).abs() <= 1.0)
            .expect("own vertical stem");
        assert!((stem.0[0].y - rect.top()).abs() <= 0.5, "case {idx}");
        if *expects_bottom {
            assert!(
                (stem.0[1].y - rect.bottom()).abs() <= 0.5,
                "case {idx} (is_last={is_last}, has_child={has_child}): expected stem to reach bottom {}, got {}",
                rect.bottom(),
                stem.0[1].y
            );
        } else {
            assert!(
                (stem.0[1].y - rect.center().y).abs() <= 1.0 && stem.0[1].y < rect.bottom() - 8.0,
                "case {idx} (is_last={is_last}, has_child={has_child}): expected stem to stop at mid_y {}, got {}",
                rect.center().y,
                stem.0[1].y
            );
        }

        // Horizontal connector arm runs from branch_x to connector_end_x near mid_y.
        let arm = row_lines
            .iter()
            .find(|(pts, _)| (pts[0].y - pts[1].y).abs() <= 0.01 && (pts[0].y - rect.center().y).abs() <= 1.0)
            .expect("horizontal connector arm");
        assert!((arm.0[0].x - layout.branch_x).abs() <= 1.0 && (arm.0[1].x - layout.connector_end_x).abs() <= 0.5, "case {idx}");
    }
}

#[test]
fn draft_row_connectors_distinguish_dotted_and_subdued_solid_while_keeping_ancestors_solid() {
    for dark in [false, true] {
        let t = Tokens::themed(dark, solidcraft_theme::ColorVision::default());
        let _tokens = solidcraft_theme::scoped_tokens(t);
        let ctx = harness::context();
        let table_left = 10.0;
        let committed_rect = Rect::from_min_size(pos2(table_left + 4.0, 20.0), vec2(320.0, 36.0));
        let dotted_rect = Rect::from_min_size(pos2(table_left + 4.0, 80.0), vec2(320.0, 36.0));
        let subdued_rect = Rect::from_min_size(pos2(table_left + 4.0, 140.0), vec2(320.0, 36.0));
        let solid_stroke = Stroke::new(1.25, t.form_dim.gamma_multiply(0.58));
        let dotted_stroke = Stroke::new(1.25, t.form_dim.gamma_multiply(0.52));
        let subdued_stroke = Stroke::new(1.0, t.form_dim.gamma_multiply(0.32));

        let mut committed_layout = None;
        let mut dotted_layout = None;
        let output = painted_frame(&ctx, vec![], |ui| {
            committed_layout = Some(paint_tree_connector(
                ui,
                table_left,
                committed_rect,
                &TreeRowSpec {
                    depth: 2,
                    ancestor_continuing: &[true, true],
                    is_last_child: true,
                    state: TreeRowState::Committed,
                    ..Default::default()
                },
            ));
            dotted_layout = Some(paint_tree_connector(
                ui,
                table_left,
                dotted_rect,
                &TreeRowSpec {
                    depth: 2,
                    ancestor_continuing: &[true, true],
                    is_last_child: true,
                    state: TreeRowState::Draft,
                    ..Default::default()
                },
            ));
            paint_tree_connector(
                ui,
                table_left,
                subdued_rect,
                &TreeRowSpec {
                    depth: 2,
                    ancestor_continuing: &[true, true],
                    is_last_child: true,
                    state: TreeRowState::Draft,
                    connector_style: Some(TreeConnectorStyle::SubduedSolid),
                    ..Default::default()
                },
            );
        });

        let committed_layout = committed_layout.unwrap();
        let dotted_layout = dotted_layout.unwrap();
        assert_eq!(dotted_layout.draft_editor_left, committed_layout.content_left);

        let segments = collect_line_segments(&output);
        let in_band = |rect: Rect| {
            segments
                .iter()
                .copied()
                .filter(move |(pts, _)| pts[0].y >= rect.top() - 0.5 && pts[1].y <= rect.bottom() + 0.5)
                .collect::<Vec<_>>()
        };

        // Committed: 2 solid ancestors + 1 solid own vertical + 1 solid own horizontal = 4 solid segments.
        let committed_lines = in_band(committed_rect);
        assert_eq!(committed_lines.len(), 4, "dark={dark}: {committed_lines:?}");
        assert!(committed_lines.iter().all(|(_, s)| *s == solid_stroke), "dark={dark}");

        // Draft (default Dotted): 2 solid ancestor lines stay solid + >= 5 short dotted own segments.
        let dotted_lines = in_band(dotted_rect);
        let solid_ancestors: Vec<_> = dotted_lines.iter().filter(|(_, s)| *s == solid_stroke).collect();
        let draft_dashes: Vec<_> = dotted_lines.iter().filter(|(_, s)| *s == dotted_stroke).collect();
        assert_eq!(solid_ancestors.len(), 2, "dark={dark}: ancestors must stay solid on draft rows");
        for (pts, _) in &solid_ancestors {
            assert!((pts[0].y - dotted_rect.top()).abs() <= 0.5 && (pts[1].y - dotted_rect.bottom()).abs() <= 0.5);
        }
        assert!(draft_dashes.len() >= 5, "dark={dark}: expected crisp dotted segments, got {}", draft_dashes.len());
        for (pts, _) in &draft_dashes {
            let len = pts[0].distance(pts[1]);
            assert!(len <= 2.05, "dark={dark}: dotted segment too long ({len} pt): {pts:?}");
            assert!(dotted_rect.expand(0.5).contains(pts[0]) && dotted_rect.expand(0.5).contains(pts[1]));
        }

        // Draft (SubduedSolid): 2 solid ancestor lines + 2 subdued solid own segments.
        let subdued_lines = in_band(subdued_rect);
        assert_eq!(subdued_lines.iter().filter(|(_, s)| *s == solid_stroke).count(), 2, "dark={dark}");
        assert_eq!(subdued_lines.iter().filter(|(_, s)| *s == subdued_stroke).count(), 2, "dark={dark}");

        // Verify Table::tree_item_row paints subtle draft tint and aligns draft editor with committed sibling.
        let committed_left = Cell::new(0.0_f32);
        let draft_left = Cell::new(0.0_f32);
        let table_out = painted_frame(&ctx, vec![], |ui| {
            table_custom(ui, "draft_tint", &[Column::new("Item", 1.0).flex()], "Empty", |ui, table| {
                table.tree_item_row(ui, "saved", &TreeRowSpec { depth: 1, ..Default::default() }, false, |ui, layout| {
                    committed_left.set(layout.content_left);
                    text(ui, "saved_item", Text::Cell);
                });
                table.tree_item_row(
                    ui,
                    "draft",
                    &TreeRowSpec { depth: 1, is_last_child: true, state: TreeRowState::Draft, ..Default::default() },
                    false,
                    |ui, layout| {
                        draft_left.set(layout.draft_editor_left);
                        text(ui, "draft_item", Text::Cell);
                    },
                );
            });
        });
        assert!((committed_left.get() - draft_left.get()).abs() <= 0.001, "dark={dark}");
        let expected_tint = t.selected_bg.gamma_multiply(0.35);
        let has_tint = table_out.shapes.iter().any(|s| {
            let mut found = false;
            harness::each_shape(&s.shape, &mut |shape| {
                if let Shape::Rect(r) = shape
                    && r.fill == expected_tint
                {
                    found = true;
                }
            });
            found
        });
        assert!(has_tint, "dark={dark}: expected subtle draft surface tint");
    }
}

#[test]
fn tree_group_supports_light_dark_square_themes_and_independent_trailing_actions() {
    for (dark, square) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut t = Tokens::themed(dark, solidcraft_theme::ColorVision::default());
        if square {
            t.radius_sm = 0;
            t.radius_md = 0;
            t.radius_xl = 0;
        }
        let _tokens = solidcraft_theme::scoped_tokens(t);
        let ctx = harness::context();
        let open = Cell::new(true);
        let add_clicked = Cell::new(false);
        let add_rect = Cell::new(Rect::NOTHING);

        let mut draw = |ui: &mut Ui| {
            table_custom(ui, "group_polish", &[Column::new("Name", 1.0).flex()], "Should not appear", |ui, table| {
                let mut is_open = open.get();
                table.tree_group(
                    ui,
                    TreeBand {
                        key: "core",
                        label: "Core Services",
                        count: 5,
                        show_count: true,
                        depth: 0,
                        continuing_levels: &[],
                        icon: "folder",
                        colour_bar: Some(t.accent),
                        preserve_case: true,
                        trailing_width: 84.0,
                        tip: Some("Core services group"),
                    },
                    &mut is_open,
                    |ui| {
                        let resp = button(ui, "Add", Button::Small);
                        add_rect.set(resp.rect);
                        if resp.clicked() {
                            add_clicked.set(true);
                        }
                    },
                );
                open.set(is_open);
                if is_open {
                    table.tree_item_row(ui, "r0", &TreeRowSpec { depth: 0, ..Default::default() }, true, |ui, _| {
                        text(ui, "gateway", Text::Cell);
                    });
                    table.tree_item_row(ui, "r1", &TreeRowSpec { depth: 0, is_last_child: true, ..Default::default() }, true, |ui, _| {
                        text(ui, "broker", Text::Cell);
                    });
                }
            });
        };

        let output = painted_frame(&ctx, vec![], &mut draw);
        assert!(!output.shapes.is_empty());

        // Empty-table placeholder is hidden because tree_item_row records rows on Table.
        let empty_shown = output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(txt) if txt.galley.job.text == "Should not appear"));
        assert!(!empty_shown, "dark={dark} square={square}");

        // Contiguous selected tree_item_rows share one unified selection fill block.
        let selection_fills = output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == CardSurface(t).selection_fill()))
            .count();
        assert_eq!(selection_fills, 1, "dark={dark} square={square}");

        // Count pill respects square themes (radius_xl == 0) and maintains WCAG AA >= 4.5 contrast.
        let pill_h = t.space_16 + t.space_2;
        let pill = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == t.selected_bg && (r.rect.height() - pill_h).abs() <= 0.1 => Some(r),
                _ => None,
            })
            .expect("count pill painted");
        let expected_radius = if square { CornerRadius::ZERO } else { CornerRadius::same((pill_h * 0.5).round() as u8) };
        assert_eq!(pill.corner_radius, expected_radius, "dark={dark} square={square}");

        let count_color = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(txt) if txt.galley.job.text == "5" => Some(txt.galley.job.sections[0].format.color),
                _ => None,
            })
            .expect("count text 5 painted");
        assert!(
            solidcraft_theme::contrast_ratio(count_color, t.selected_bg) >= 4.5,
            "dark={dark} square={square}: count text contrast below 4.5"
        );

        // Clicking the trailing action button fires it WITHOUT folding the group.
        let trailing_center = add_rect.get().center();
        painted_frame(&ctx, harness::pointer(trailing_center, true), &mut draw);
        painted_frame(&ctx, harness::pointer(trailing_center, false), &mut draw);
        assert!(add_clicked.get(), "dark={dark} square={square}: trailing button click missed");
        assert!(open.get(), "dark={dark} square={square}: trailing button click must not fold group");

        // Clicking the band body left of the trailing strip folds the group.
        let band = registry::rect_of("dialog:table:group_polish:group:core").unwrap();
        let toggle_at = pos2(band.left() + 48.0, band.center().y);
        painted_frame(&ctx, harness::pointer(toggle_at, true), &mut draw);
        painted_frame(&ctx, harness::pointer(toggle_at, false), &mut draw);
        assert!(!open.get(), "dark={dark} square={square}: band body click should fold group");
    }
}
