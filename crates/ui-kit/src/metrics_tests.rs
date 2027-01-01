use crate::metrics::dimension;
use crate::test_support::*;
use crate::*;
use solidcraft_theme::Tokens;

use solidcraft_ui_registry as registry;

#[test]
fn non_finite_and_tiny_row_widths_are_sanitized() {
    assert_eq!(dimension(f32::NAN), 0.0);
    assert_eq!(dimension(f32::INFINITY), 0.0);
    assert_eq!(dimension(-10.0), 0.0);
    let ctx = crate::test_support::context();
    for width in [0.0, 1.0, 12.0] {
        frame(&ctx, vec![], |ui| {
            ui.set_width(width);
            row(ui, "Tiny", |ui| {
                let mut value = String::new();
                field(ui, &mut value);
            });
        });
        assert!(registry::rect_of("dialog:row:Tiny").unwrap().is_finite());
    }
}

#[test]
fn a_growing_form_widens_past_the_cap_and_publishes_the_card_extra() {
    // #10620: inside `grow_form` the label column takes the width the widest label needs,
    // past the 1.6x cap an ordinary form clamps to, and the card's owner is told by how much
    // the card must widen so the control column keeps its room.
    let ctx = crate::test_support::context();
    let t = Tokens::get();
    let key = egui::Id::unique("grow-test");
    let long = "Anpassung an Leitkurve";
    let mut label = None;
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(300.0);
            scope_grow(ui, key, 300.0, |ui| {
                let mut value = String::new();
                row(ui, long, |ui| field(ui, &mut value));
            });
        });
        output.textures_delta.clear();
        label = registry::rect_of(&format!("dialog:label:{long}"));
    }
    let label = label.unwrap();
    let measured = ctx.fonts_mut(|f| f.layout_no_wrap(long.to_owned(), egui::FontId::proportional(t.font_label), t.dialog_label)).size().x;
    assert!(label.width() > t.form_label_width * 1.6, "past the ordinary cap: {label:?}");
    assert!(label.width() >= measured, "the label fits its column: {label:?} vs {measured}");
    let extra = ctx.data(|d| d.get_temp::<f32>(key)).unwrap();
    assert!((extra - (label.width() - t.form_label_width * 1.6)).abs() < 0.01, "the card grows only past the cap: {extra}");
}

#[test]
fn file_tiles_are_fixed_height_bounded_and_disabled_actions_stay_inert() {
    let ctx = crate::test_support::context();
    for width in [80.0, 264.0, 680.0] {
        frame(&ctx, vec![], |ui| {
            ui.set_width(width);
            let tile = FileView::action_tile(ui, "file:new", width, "new", "New design", "Millimetres", true);
            assert_eq!(tile.rect.height(), solidcraft_theme::Tokens::get().file_tile_height);
            assert!(tile.rect.width() <= width);
            let row = FileView::nav_row(ui, "file:save", "Save", "Ctrl+S", false, false);
            assert!(!row.enabled());
            assert!(!row.clicked());
            assert_eq!(row.rect.height(), solidcraft_theme::Tokens::get().file_nav_height);
        });
    }
}

#[test]
fn file_grid_has_only_between_row_gaps_and_recovery_actions_fit_narrow_widths() {
    let ctx = crate::test_support::context();
    frame(&ctx, vec![], |ui| {
        ui.set_width(280.0);
        let mut rects = Vec::new();
        ui.spacing_mut().item_spacing.y = 0.0;
        let before = ui.cursor().top();
        FileView::grid(ui, "grid", 240.0, 2, |ui, _, width| {
            rects.push(FileView::action_tile(ui, "tile", width, "new", "New", "Millimetres", true).rect);
        });
        assert!((rects[1].top() - rects[0].bottom() - solidcraft_theme::Tokens::get().file_grid_gap).abs() < 0.1);
        assert!(
            (ui.cursor().top() - before - 2.0 * solidcraft_theme::Tokens::get().file_tile_height - solidcraft_theme::Tokens::get().file_grid_gap)
                .abs()
                < 0.1
        );
        let (recover, discard) = FileView::recovery_banner(
            ui,
            "recovery",
            crate::file_view::RecoveryMessage {
                title: "Recovered",
                before_filename: " ",
                filename: "enclosure.solidcraft",
                after_filename: " · just now",
            },
            "Recover",
            Some("Discard"),
        );
        let discard = discard.expect("single-entry banner has discard");
        assert!(!recover.rect.intersects(discard.rect));
        assert!(recover.rect.is_positive() && discard.rect.is_positive());
        assert!(recover.rect.left() >= ui.min_rect().left());
        assert!(discard.rect.right() <= ui.max_rect().right());
    });
}

#[test]
fn file_grid_cells_use_vertical_layout_even_inside_a_horizontal_parent() {
    let ctx = crate::test_support::context();
    frame(&ctx, vec![], |ui| {
        ui.set_width(680.0);
        let mut rects = Vec::new();
        FileView::grid(ui, "aligned", 240.0, 2, |ui, index, width| {
            rects.push(FileView::action_tile(ui, &format!("tile-{index}"), width, "new", "New", "Millimetres", true).rect);
        });
        assert!((rects[0].top() - rects[1].top()).abs() < 0.1);
        let (_, discard) = FileView::recovery_banner(
            ui,
            "summary",
            crate::file_view::RecoveryMessage { title: "2 designs recovered", before_filename: "", filename: "", after_filename: "" },
            "Review",
            None,
        );
        assert!(discard.is_none(), "a summary cannot discard an arbitrary design");
    });
}

#[test]
fn sample_grid_stretches_each_row_without_clipping_long_descriptions() {
    let ctx = crate::test_support::context();
    let mut cards = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(680.0, 600.0))), ..Default::default() },
        |ui| {
            ui.set_width(680.0);
            cards = FileView::sample_grid(ui, "samples", &[
                SampleCard { title: "Plate", description: "Short description", icon: "new".into(), thumbnail: None },
                SampleCard { title: "Enclosure", description: "Long descriptive sample text that wraps across several lines while preserving every word through the final marker.", icon: "new".into(), thumbnail: None },
            ]);
        },
    );
    output.textures_delta.clear();
    assert_eq!(cards.len(), 2);
    assert!((cards[0].rect.top() - cards[1].rect.top()).abs() < 0.1);
    assert!((cards[0].rect.bottom() - cards[1].rect.bottom()).abs() < 0.1);
    let long = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text.contains("final marker") => Some((shape.clip_rect, text)),
            _ => None,
        })
        .expect("the entire description is painted");
    let text_rect = egui::Rect::from_min_size(long.1.pos, long.1.galley.size());
    assert!(cards[1].rect.contains_rect(text_rect));
    assert!(long.0.contains_rect(text_rect), "the complete description must fit its clip");
}

#[test]
fn a_tile_taller_than_its_text_area_keeps_the_title_at_the_top() {
    // #7483: centring a title and a two-row caption taller than the tile put the title's top
    // above the tile, where it was clipped.
    let area = egui::Rect::from_min_max(egui::pos2(0.0, 16.0), egui::pos2(100.0, 68.0));
    assert_eq!(crate::file_view::text_top(area, 40.0), 22.0, "a group that fits is centred");
    assert_eq!(crate::file_view::text_top(area, 60.0), 16.0, "a taller group starts at the top");
}

#[test]
fn compact_table_row_height_drops_space_8_and_regular_is_unchanged() {
    let t = Tokens::get();
    assert_eq!(TableDensity::default(), TableDensity::Regular);
    assert_eq!(table_row_height(), t.control_height + t.space_8);
    assert_eq!(compact_table_row_height(), t.control_height);
    assert_eq!(TableDensity::Regular.row_height(), table_row_height());
    assert_eq!(TableDensity::Compact.row_height(), compact_table_row_height());
    assert!(compact_table_row_height() < table_row_height());
}

#[test]
fn a_growing_form_with_a_nested_scope_card_settles_without_discarding_every_frame() {
    let t = Tokens::get();
    let base_card = t.form_card_width + 2.0 * t.space_24;
    // The first label fits the wide card's column; the second one makes the card grow.
    for (long, grows) in [("Ghost Frame Members", false), ("Ghost Frame Members of the Selected Section", true)] {
        let ctx = crate::test_support::context();
        let key = egui::Id::unique("grow-nested-scope");
        for _ in 0..4 {
            let grow = ctx.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(base_card + grow);
                scope_grow(ui, key, base_card, |ui| {
                    let mut v = String::new();
                    row(ui, "Section Source", |ui| field(ui, &mut v));
                    scope(ui, |ui| {
                        ui.set_width((base_card + grow - t.space_16).max(120.0));
                        row(ui, "Anchor", |ui| field(ui, &mut v));
                    });
                    row(ui, long, |ui| field(ui, &mut v));
                });
            });
            out.textures_delta.clear();
        }
        let before = ctx.cumulative_pass_nr();
        let grow = ctx.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(base_card + grow);
            scope_grow(ui, key, base_card, |ui| {
                let mut v = String::new();
                row(ui, "Section Source", |ui| field(ui, &mut v));
                scope(ui, |ui| {
                    ui.set_width((base_card + grow - t.space_16).max(120.0));
                    row(ui, "Anchor", |ui| field(ui, &mut v));
                });
                row(ui, long, |ui| field(ui, &mut v));
            });
        });
        out.textures_delta.clear();
        assert_eq!(ctx.cumulative_pass_nr() - before, 1, "nested scope must not trigger infinite request_discard");
        assert_eq!(grow > 0.0, grows, "{long}: grown by {grow}");
    }
}
