use crate::test_support::*;
use crate::*;

use egui::Ui;
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

#[test]
fn host_window_ledger_is_opt_in_pass_scoped_identity_aware_and_fail_closed() {
    let ctx = crate::test_support::context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let first = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 80.0));
    let moved = first.translate(egui::vec2(30.0, 40.0));
    let id = egui::Id::unique("actual_window_identity");
    let mut passes = 0;
    crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
        passes += 1;
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()));
        Container::record_host_window(ui.ctx(), id, Some(first));
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()), "a producer cannot activate collection without the host");
        Container::begin_host_windows(ui.ctx());
        Container::record_host_window(ui.ctx(), id, Some(first));
        Container::record_host_window(ui.ctx(), id, Some(moved));
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(vec![moved]), "an identity update replaces its old footprint");
        Container::record_host_window(ui.ctx(), id, None);
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()));
        Container::record_host_window(ui.ctx(), id, Some(first));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("prove persistent window footprints do not leak into a retry pass");
        }
    });
    assert!(passes >= 2);
    crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()), "a new frame cannot reuse the preceding footprint");
    });
    for bad in [
        egui::Rect::from_min_size(egui::pos2(f32::NAN, 0.0), egui::vec2(10.0, 10.0)),
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(f32::INFINITY, 10.0)),
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::ZERO),
    ] {
        crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            Container::begin_host_windows(ui.ctx());
            Container::record_host_window(ui.ctx(), id, Some(bad));
            assert!(Container::host_window_regions(ui.ctx()).is_none());
            Container::record_host_window(ui.ctx(), id, None);
            assert!(Container::host_window_regions(ui.ctx()).is_none(), "removal cannot erase a hostile-footprint failure in this pass");
        });
    }
    crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
        Container::begin_host_windows(ui.ctx());
        for index in 0..256 {
            Container::record_host_window(ui.ctx(), egui::Id::unique(("bounded_window", index)), Some(first));
        }
        assert_eq!(Container::host_window_regions(ui.ctx()).unwrap().len(), 256);
        Container::record_host_window(ui.ctx(), egui::Id::unique(("bounded_window", 0)), Some(moved));
        assert_eq!(Container::host_window_regions(ui.ctx()).unwrap().len(), 256, "repainting a known window consumes no extra capacity");
        Container::record_host_window(ui.ctx(), egui::Id::unique(("bounded_window", 256)), Some(first));
        assert!(Container::host_window_regions(ui.ctx()).is_none(), "overflow must refuse the whole snapshot instead of truncating windows");
        Container::record_host_window(ui.ctx(), egui::Id::unique(("bounded_window", 0)), None);
        assert!(Container::host_window_regions(ui.ctx()).is_none());
    });
    let peer = egui::ViewportId::from_hash_of("independent_native_host");
    let mut input = egui::RawInput { viewport_id: peer, screen_rect: Some(screen), ..Default::default() };
    input.viewports.entry(peer).or_default().parent = Some(egui::ViewportId::ROOT);
    crate::test_support::raw_frame(&ctx, input, |ui| {
        assert_eq!(ui.ctx().viewport_id(), peer);
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()), "another viewport cannot inherit root's exhausted ledger");
        Container::begin_host_windows(ui.ctx());
        Container::record_host_window(ui.ctx(), id, Some(moved));
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(vec![moved]));
    });
    crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
        Container::begin_host_windows(ui.ctx());
        assert_eq!(Container::host_window_regions(ui.ctx()), Some(Vec::new()), "root's next pass recovers without peer footprints");
    });
}

#[test]
fn actual_feature_and_system_windows_publish_visible_paint_but_popups_and_modals_do_not() {
    for scale in [1.0, 2.0] {
        for background in [false, true] {
            let ctx = crate::test_support::context();
            ctx.set_pixels_per_point(scale);
            ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
            for visible in [false, true, true] {
                crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                    Container::begin_host_windows(ui.ctx());
                    let id = egui::Id::unique("actual_feature_ledger_producer");
                    let container = Container::new(ui.ctx(), Surface::Feature);
                    let frame = Panel::feature_frame(ui.ctx(), crate::LayoutMode::Floating, crate::frame::Side::Left);
                    let stock = container
                        .window("Persistent feature")
                        .id(id)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .scroll(false)
                        .fade_in(false)
                        .fade_out(false)
                        .frame(frame)
                        .fixed_pos(egui::pos2(20.0, 20.0));
                    let shown = container::FeatureWindow::new(stock, id, frame)
                        .show_background(ui.ctx(), background.then_some(host_marker), |ui| {
                            let visible = ui.is_visible() && !ui.is_sizing_pass();
                            ui.disable();
                            ui.set_min_size(egui::vec2(160.0, 90.0));
                            let leaf = ui.button("Disabled content still paints");
                            assert!(!leaf.enabled());
                            visible
                        })
                        .unwrap();
                    assert_eq!(shown.inner, Some(visible));
                    let feature = Container::host_window_regions(ui.ctx()).unwrap();
                    assert_eq!(feature, if visible { vec![shown.response.rect] } else { Vec::new() });
                    Window::new(egui::Id::unique("actual_system_ledger_producer"), "", "Persistent system window")
                        .placed(egui::Align2::LEFT_TOP, egui::pos2(400.0, 20.0))
                        .surface(ui.ctx(), false, |ui| {
                            ui.disable();
                            ui.label("Visible system content");
                            (false, Action::None)
                        });
                    let windows = Container::host_window_regions(ui.ctx()).unwrap();
                    assert_eq!(windows.len(), if visible { 2 } else { 0 });
                    if visible {
                        assert!(windows.contains(&shown.response.rect));
                        assert!(windows.contains(&registry::rect_of("dialog:window").unwrap()));
                    }
                    Container::new(ui.ctx(), Surface::Popup)
                        .area(egui::Id::unique("transient_popup_not_a_fit_obstacle"))
                        .fixed_pos(egui::pos2(600.0, 400.0))
                        .show(ui.ctx(), |ui| {
                            ui.label("Transient popup");
                        });
                    Container::new(ui.ctx(), Surface::Canvas)
                        .area(egui::Id::unique("model_following_area_not_a_fit_obstacle"))
                        .fixed_pos(egui::pos2(600.0, 500.0))
                        .show(ui.ctx(), |ui| {
                            ui.label("Model-following value box");
                        });
                    Window::new(egui::Id::unique("modal_system_wrapper_not_a_fit_obstacle"), "", "Modal system window").surface(
                        ui.ctx(),
                        true,
                        |ui| {
                            ui.label("Modal system content");
                            (false, Action::None)
                        },
                    );
                    Container::new(ui.ctx(), Surface::Window).modal(egui::Id::unique("modal_not_a_persistent_fit_obstacle")).show(ui.ctx(), |ui| {
                        ui.label("Modal content");
                    });
                    assert_eq!(
                        Container::host_window_regions(ui.ctx()),
                        Some(windows),
                        "popup, modal and model-following wrappers cannot register persistent windows"
                    );
                });
            }
        }
    }
}

#[test]
fn universal_kit_chrome_uses_one_container_and_preserves_parent_clipping_and_focus_semantics() {
    use crate::panel_host::{HostChrome, panel_host_control, panel_host_sash, panel_host_surface};
    let mut t = Tokens::get();
    let bevel = solidcraft_theme::Bevel { width: 1.0, highlight: t.form_ink, light: t.control_border, shadow: t.form_dim, dark_shadow: t.border };
    t.borders.primary = Some(egui::Stroke::new(1.0, t.border));
    t.borders.bevel = Some(bevel);
    t.borders.primary_inset = Some(solidcraft_theme::InsetBorder { stroke: egui::Stroke::new(0.75, t.form_error), gap: 3.0 });
    let _tokens = solidcraft_theme::scoped_tokens(t);
    let ctx = crate::test_support::context();
    ctx.enable_accesskit();
    let bounds = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(160.0, 120.0));
    let clip = egui::Rect::from_min_max(bounds.min + egui::vec2(5.0, 5.0), bounds.max);
    let header = egui::Rect::from_min_size(bounds.min, egui::vec2(bounds.width(), 32.0));
    let sash = egui::Rect::from_min_size(egui::pos2(bounds.left(), bounds.bottom() - 4.0), egui::vec2(bounds.width(), 4.0));
    let mut calls = 0;
    let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.set_clip_rect(clip);
        panel_host_surface(
            ui,
            egui::Id::unique("synthetic-section"),
            bounds,
            false,
            panel_host_frame(ui.ctx(), false).fill,
            None,
            |ui, content_clip| {
                calls += 1;
                assert_eq!(ui.clip_rect(), clip);
                assert!(clip.contains_rect(content_clip));
                let outer_frames = ui.stack().iter().filter(|node| node.frame().fill != egui::Color32::TRANSPARENT).count();
                assert!(outer_frames <= 1, "a section must not introduce nested outer frames");
                let title = panel_host_control(
                    ui,
                    egui::Id::unique("synthetic-header"),
                    header,
                    HostChrome {
                        label: "Synthetic long localized panel title",
                        icon: Some("list"),
                        icon_only: false,
                        attention: true,
                        selected: false,
                        enabled: true,
                        drag: true,
                        title: true,
                        grip_only: false,
                        rtl: false,
                    },
                );
                let resize = panel_host_sash(
                    ui,
                    egui::Id::unique("synthetic-sash"),
                    sash,
                    sash,
                    "Resize synthetic neighbours",
                    crate::panel_host::SashAxis::Horizontal,
                    bounds.height(),
                    true,
                );
                assert!(title.sense.is_focusable());
                assert!(resize.sense.is_focusable());
                assert_eq!(title.rect, header);
                assert_eq!(resize.rect, sash);
            },
        );
    });
    assert!(calls >= 1);
    let tree = output.platform_output.accesskit_update.as_ref().unwrap();
    for label in ["Synthetic long localized panel title", "Resize synthetic neighbours"] {
        assert!(tree.nodes.iter().any(|(_, node)| node.label() == Some(label)), "actual focusable widget: {label}");
    }
    let separator = &tree.nodes.iter().find(|(_, node)| node.label() == Some("Resize synthetic neighbours")).unwrap().1;
    assert_eq!(separator.role(), egui::accesskit::Role::Splitter);
    assert_eq!(separator.orientation(), Some(egui::accesskit::Orientation::Horizontal));
    assert_eq!(separator.numeric_value(), Some(f64::from(bounds.height())));
    let translated = sash.translate(egui::vec2(35.0, 27.0));
    let moved = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        let response = panel_host_sash(
            ui,
            egui::Id::unique("synthetic-sash"),
            translated,
            translated,
            "Resize synthetic neighbours",
            crate::panel_host::SashAxis::Horizontal,
            bounds.height(),
            true,
        );
        assert_eq!(response.rect, translated);
    });
    let moved_separator = &moved
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Resize synthetic neighbours"))
        .unwrap()
        .1;
    assert_eq!(moved_separator.numeric_value(), separator.numeric_value(), "moving the same controlled panel cannot announce a resize");
    let (mut bevel_edges, mut inset_borders) = (0, 0);
    for shape in &output.shapes {
        assert!(clip.contains_rect(shape.clip_rect), "chrome paint must not escape its inherited clip");
        crate::test_support::each_shape(&shape.shape, &mut |paint| match paint {
            egui::Shape::LineSegment { stroke, .. }
                if stroke.width == bevel.width && [bevel.highlight, bevel.light, bevel.shadow, bevel.dark_shadow].contains(&stroke.color) =>
            {
                bevel_edges += 1;
            }
            egui::Shape::Rect(rect) if rect.stroke.color == t.form_error => {
                assert!(!clip.contains_rect(rect.rect), "the partial clip must actually trim the inset border");
                inset_borders += 1;
            }
            _ => {}
        });
    }
    assert!(bevel_edges > 0 && inset_borders > 0, "exercise both decorations under the inherited partial clip");
}

#[test]
fn universal_surface_uses_adaptive_workspace_fill_and_rounding_with_safe_content_clip() {
    use crate::LayoutMode;
    let bounds = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(320.0, 180.0));
    for dark in [false, true] {
        let mut tokens = if dark { Tokens::dark() } else { Tokens::light() };
        tokens.panel = tokens.panel.gamma_multiply(0.8);
        let _tokens = solidcraft_theme::scoped_tokens(tokens);
        for layout in [LayoutMode::Floating, LayoutMode::Docked] {
            for free_card in [false, true] {
                let ctx = crate::test_support::context();
                layout.publish(&ctx);
                let shared = if free_card { Container::floating_card(Surface::Panel) } else { Container::new(&ctx, Surface::Panel) };
                let expected = shared.frame(&ctx, tokens.panel, crate::frame::Side::Left);
                if free_card {
                    // A new floating Area first measures invisibly, even with fade disabled.
                    crate::test_support::raw_frame(&ctx, egui::RawInput { time: Some(0.0), ..Default::default() }, |ui| {
                        panel_host_surface(ui, egui::Id::unique("adaptive-surface"), bounds, free_card, expected.fill, None, |_, _| {});
                    });
                }
                for time in [1.0, 2.0] {
                    let output = crate::test_support::raw_frame(&ctx, egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
                        panel_host_surface(ui, egui::Id::unique("adaptive-surface"), bounds, free_card, expected.fill, None, |ui, clip| {
                            assert!(ui.is_visible() && !ui.is_sizing_pass(), "assert the first visible paint and its subsequent frame");
                            assert!(bounds.contains_rect(clip));
                            let stroke = expected.stroke.width;
                            for (corner, center, radius) in [
                                (clip.left_top(), bounds.left_top(), expected.corner_radius.nw),
                                (clip.right_top(), bounds.right_top(), expected.corner_radius.ne),
                                (clip.left_bottom(), bounds.left_bottom(), expected.corner_radius.sw),
                                (clip.right_bottom(), bounds.right_bottom(), expected.corner_radius.se),
                            ] {
                                let radius = f32::from(radius);
                                let inward = egui::vec2(
                                    if center.x == bounds.left() { radius } else { -radius },
                                    if center.y == bounds.top() { radius } else { -radius },
                                );
                                if radius > stroke {
                                    assert!(corner.distance(center + inward) <= radius - stroke + 0.001);
                                }
                            }
                            // A controller may paint an oversized rectangular body;
                            // its inherited content clip must still protect corners.
                            ui.painter().with_clip_rect(clip).rect_filled(bounds, 0, tokens.control_fill);
                        });
                    });
                    let mut backgrounds = 0;
                    for shape in &output.shapes {
                        crate::test_support::each_shape(&shape.shape, &mut |shape| {
                            if let egui::Shape::Rect(rect) = shape
                                && rect.rect == bounds
                                && rect.stroke == expected.stroke
                            {
                                assert_eq!(rect.fill, expected.fill, "shared frame alpha is stable from the first visible paint");
                                assert_eq!(rect.corner_radius, expected.corner_radius);
                                assert!(rect.fill.a() < 255, "the host must retain the shared frame's alpha");
                                backgrounds += 1;
                            }
                        });
                    }
                    assert!(backgrounds > 0, "actual bounded background must use the shared frame");
                }
            }
        }
    }
}

#[test]
fn universal_header_reuses_title_font_and_six_dot_grip_without_idle_control_tiles() {
    let t = Tokens::get();
    let title = egui::Rect::from_min_size(egui::pos2(30.0, 30.0), egui::vec2(300.0, t.form_header_height));
    let tab = title.translate(egui::vec2(0.0, title.height()));
    let group = tab.translate(egui::vec2(0.0, tab.height()));
    for rtl in [false, true] {
        let ctx = crate::test_support::context();
        let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            for (bounds, is_title, label) in [(title, true, "Shared title"), (tab, false, "Shared tab")] {
                let response = panel_host_control(
                    ui,
                    egui::Id::unique(label),
                    bounds,
                    HostChrome {
                        label,
                        icon: None,
                        icon_only: false,
                        attention: false,
                        selected: false,
                        enabled: true,
                        drag: true,
                        title: is_title,
                        grip_only: false,
                        rtl,
                    },
                );
                assert_eq!(response.rect, bounds, "paint insets must preserve the exact target");
                assert!(response.sense.is_focusable());
            }
            let grip = egui::Rect::from_center_size(
                egui::pos2(if rtl { group.right() - t.space_10 } else { group.left() + t.space_10 }, group.center().y),
                egui::vec2(t.space_10 + t.space_8, group.height()),
            );
            let response = panel_host_control(
                ui,
                egui::Id::unique("group-grip"),
                grip,
                HostChrome {
                    label: "Accessible active panel",
                    icon: None,
                    icon_only: false,
                    attention: false,
                    selected: false,
                    enabled: true,
                    drag: true,
                    title: true,
                    grip_only: true,
                    rtl,
                },
            );
            assert_eq!(response.rect, grip);
            assert!(response.sense.is_focusable());
        });
        let (mut titles, mut tabs, mut dots, mut group_dots) = (0, 0, 0, 0);
        for clipped in &output.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| match shape {
                egui::Shape::Text(text) if text.galley.job.text == "Shared title" => {
                    assert_eq!(text.galley.job.sections.first().unwrap().format.font_id, crate::type_face::semibold(t.font_heading));
                    titles += 1;
                }
                egui::Shape::Text(text) if text.galley.job.text == "Shared tab" => {
                    assert_eq!(text.galley.job.sections.first().unwrap().format.font_id, egui::FontId::proportional(t.font_label));
                    tabs += 1;
                }
                egui::Shape::Text(text) => {
                    assert_ne!(text.galley.job.text, "Accessible active panel", "grip accessibility name is not a duplicate painted title")
                }
                egui::Shape::Circle(dot) if title.contains(dot.center) && dot.fill == t.text_dim => {
                    assert_eq!(dot.center.x > title.center().x, rtl, "grip follows the leading edge");
                    dots += 1;
                }
                egui::Shape::Circle(dot) if group.contains(dot.center) && dot.fill == t.text_dim => {
                    group_dots += 1;
                }
                egui::Shape::Rect(rect) => assert_ne!(rect.fill, t.panel_header, "idle controls share the outer background"),
                _ => {}
            });
        }
        assert_eq!((titles, tabs, dots, group_dots), (1, 1, 6, 6));
    }
}

#[test]
fn universal_drag_source_changes_only_label_ink_and_keeps_existing_fonts() {
    let t = Tokens::get();
    for (title, selected, attention, enabled) in
        [(true, false, false, true), (false, true, true, true), (false, false, false, true), (false, false, false, false)]
    {
        let ctx = crate::test_support::context();
        let bounds = egui::Rect::from_min_size(egui::pos2(30.0, 30.0), egui::vec2(300.0, t.form_header_height));
        let other = bounds.translate(egui::vec2(0.0, bounds.height()));
        let ink = if !enabled {
            t.form_dim
        } else if attention {
            t.form_primary
        } else {
            t.form_ink
        };
        let font = if title {
            crate::type_face::semibold(t.font_heading)
        } else if selected {
            crate::type_face::semibold(t.font_label)
        } else {
            egui::FontId::proportional(t.font_label)
        };
        let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            for (rect, label, opacity) in [(bounds, "Moved title", 0.5), (other, "Other title", 1.0)] {
                let response = panel_host_control_label_opacity(
                    ui,
                    egui::Id::unique(label),
                    rect,
                    HostChrome { label, icon: None, icon_only: false, attention, selected, enabled, drag: true, title, grip_only: false, rtl: false },
                    opacity,
                );
                assert_eq!(response.rect, rect);
                assert_eq!(response.sense, if enabled { egui::Sense::click_and_drag() } else { egui::Sense::hover() });
            }
        });
        let (mut moved, mut others, mut dots) = (0, 0, 0);
        for clipped in &output.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| match shape {
                egui::Shape::Text(text) if matches!(text.galley.job.text.as_str(), "Moved title" | "Other title") => {
                    let dim = text.galley.job.text == "Moved title";
                    for section in &text.galley.job.sections {
                        assert_eq!(section.format.color, ink.gamma_multiply(if dim { 0.5 } else { 1.0 }));
                        assert_eq!(section.format.font_id, font);
                    }
                    if dim {
                        moved += 1;
                    } else {
                        others += 1;
                    }
                }
                egui::Shape::Circle(dot) if title && (bounds.contains(dot.center) || other.contains(dot.center)) => {
                    assert_eq!(dot.fill, t.text_dim, "grip ink remains unchanged");
                    dots += 1;
                }
                egui::Shape::Rect(rect) if selected && (rect.rect.intersects(bounds) || rect.rect.intersects(other)) => {
                    assert_eq!(rect.fill, t.selected_bg, "selection fill remains unchanged");
                }
                _ => {}
            });
        }
        assert_eq!((moved, others, dots), (1, 1, if title { 12 } else { 0 }));
    }
}

#[test]
fn universal_drag_badge_keeps_display_order_on_one_line_and_clamps_without_allocating_input_or_layout() {
    let t = Tokens::get();
    let domain = egui::Rect::from_min_max(egui::pos2(20.0, 30.0), egui::pos2(440.0, 330.0));
    let logical = "אחד שניים שלושה ארבעה חמישה שישה שבעה שמונה תשעה עשרה אחרון";
    let hebrew = solidcraft_ui_text::bidi::visual(logical).into_owned();
    assert_ne!(hebrew, logical, "exercise an already display-ordered eleven-word Hebrew title");
    let narrow = egui::Rect::from_min_size(domain.min, egui::vec2(180.0, 600.0));
    for (scale, rtl) in [(1.0, false), (2.0, true)] {
        let ctx = crate::test_support::context();
        ctx.set_pixels_per_point(scale);
        for (title, domain) in
            [("Full title".to_owned(), domain), ("Full current presentation title without ellipsis ".repeat(5), domain), (hebrew.clone(), narrow)]
        {
            let clip = domain.shrink(20.0);
            for at in [
                clip.center(),
                clip.left_top() + egui::vec2(1.0, 1.0),
                clip.right_bottom() - egui::vec2(1.0, 1.0),
                egui::pos2(-20.0, -20.0),
                egui::pos2(f32::NAN, 100.0),
            ] {
                let visible = at.is_finite() && clip.contains(at);
                let mut layer = None;
                let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
                    ui.set_clip_rect(clip);
                    layer = Some(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("panel_preview")));
                    let before = ui.min_rect();
                    panel_host_drag_title(ui, &title, at, domain, rtl);
                    assert_eq!(ui.min_rect(), before, "paint-only feedback allocates no layout");
                });
                let (mut labels, mut backgrounds) = (0, 0);
                for clipped in &output.shapes {
                    crate::test_support::each_shape(&clipped.shape, &mut |shape| match shape {
                        egui::Shape::Text(text) if text.galley.job.text == title => {
                            assert!(clip.contains_rect(clipped.clip_rect));
                            let text_bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                            assert!(text_bounds.intersects(clipped.clip_rect));
                            let padding = t.space_8.min(clip.width() / 4.0);
                            let aligned = if rtl {
                                text_bounds.right() - (clipped.clip_rect.right() - padding)
                            } else {
                                text_bounds.left() - (clipped.clip_rect.left() + padding)
                            };
                            assert!(aligned.abs() < 0.01, "keep the reading start visible when the full galley exceeds its clip");
                            assert!(
                                text.galley.job.sections.iter().all(|section| section.format.color == t.form_ink
                                    && section.format.font_id == egui::FontId::proportional(t.font_label))
                            );
                            assert_eq!(text.galley.rows.len(), 1, "never reflow already display-ordered words");
                            if title == hebrew {
                                assert_eq!(text.galley.job.text, hebrew, "preserve display order without a second bidi pass");
                                assert!(text_bounds.width() > clipped.clip_rect.width(), "the narrow Hebrew case must exercise clipping");
                                if rtl {
                                    assert!(text_bounds.left() < clipped.clip_rect.left());
                                }
                            }
                            labels += 1;
                        }
                        egui::Shape::Rect(rect) if rect.fill == t.dialog_body.to_opaque() && rect.corner_radius == t.radius_sm.into() => {
                            assert!(clip.contains_rect(rect.rect));
                            assert_ne!(ctx.layer_id_at(rect.rect.center()), layer, "no tooltip Area or input shield");
                            if title == "Full title" && at == clip.center() {
                                assert_eq!(rect.rect.center().x < at.x, rtl, "cursor offset mirrors with direction");
                            }
                            backgrounds += 1;
                        }
                        _ => {}
                    });
                }
                assert_eq!((labels, backgrounds), if visible { (1, 1) } else { (0, 0) });
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum BlurHost {
    Frame,
    Edge(Edge),
    Window,
}

const BLUR_HOSTS: [BlurHost; 6] = [
    BlurHost::Frame,
    BlurHost::Edge(Edge::Left),
    BlurHost::Edge(Edge::Right),
    BlurHost::Edge(Edge::Top),
    BlurHost::Edge(Edge::Bottom),
    BlurHost::Window,
];

/// Compare the actual stock hosts against the app helpers without requiring a GPU.
/// mode: 0 = stock, 1 = production zero path, 2 = injected positive marker.
fn blur_host_fixture(host: BlurHost, mode: u8, position: egui::Pos2, transform: egui::emath::TSTransform) -> (egui::FullOutput, String) {
    let ctx = crate::test_support::context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    let container = Container::for_layout(crate::LayoutMode::Floating, Surface::Feature);
    let frame = container
        .frame(&ctx, egui::Color32::from_rgba_unmultiplied(40, 80, 100, 180), crate::frame::Side::Left)
        .stroke(egui::Stroke::new(2.5, egui::Color32::WHITE))
        .inner_margin(egui::Margin { left: 9, right: 13, top: 7, bottom: 11 })
        .outer_margin(egui::Margin { left: -2, right: 3, top: -1, bottom: 4 })
        .corner_radius(egui::CornerRadius { nw: 3, ne: 7, sw: 11, se: 15 });
    let id = egui::Id::unique("stock host fixture");
    let mut output = egui::FullOutput::default();
    let mut observation = String::new();
    for _ in 0..3 {
        output = crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            ui.multiply_opacity(0.75);
            let mut body = |ui: &mut egui::Ui| {
                let stack: Vec<_> = ui.stack().iter().map(|node| (node.scope_id, node.kind(), *node.frame())).collect();
                let semantic = format!("{:?}", (ui.scope_id(), ui.max_rect(), ui.clip_rect(), ui.stack().bg_color(), stack));
                ui.allocate_space(egui::vec2(83.0, 47.0));
                let response = ui.button("Content stays above its frame");
                // A child changing its content clip must not cut the host's padding/border.
                ui.set_clip_rect(ui.clip_rect().shrink(6.0));
                observation = format!("{semantic} {:?}", (response.id, response.rect, ui.min_rect()));
            };
            let background: Option<container::Background> = (mode == 2).then_some(host_marker);
            let response = match host {
                BlurHost::Frame => {
                    if mode == 0 {
                        let shown = frame.show(ui, &mut body);
                        Container::paint_inset(ui.painter(), shown.response.rect - frame.outer_margin, frame);
                        shown.response
                    } else if mode == 1 {
                        container.show_frame(ui, frame, screen, &mut body).response
                    } else {
                        container.show_frame_background(ui, frame, screen, background, &mut body).response
                    }
                }
                BlurHost::Edge(edge) => {
                    let panel = container.edge(id, edge).exact_size(170.0).resizable(false);
                    if mode == 0 {
                        panel.frame(frame).show(ui, &mut body).response
                    } else if mode == 1 {
                        container.show_edge(ui, panel, frame, &mut body).response
                    } else {
                        Container::show_edge_background(ui, panel, frame, background, &mut body).response
                    }
                }
                BlurHost::Window => {
                    let window = container
                        .window("Stock host fixture")
                        .id(id)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .scroll(false)
                        .fade_in(false)
                        .fade_out(false)
                        .constrain(false)
                        .fixed_pos(position)
                        .frame(frame);
                    if mode == 0 {
                        window.show(&ctx, &mut body).unwrap().response
                    } else {
                        let window = container::FeatureWindow::new(window, id, frame);
                        if mode == 1 { window.show(&ctx, &mut body) } else { window.show_background(&ctx, background, &mut body) }.unwrap().response
                    }
                }
            };
            observation.push_str(&format!(" {:?}", (response.id, response.rect)));
            let layer = if matches!(host, BlurHost::Window) { egui::LayerId::new(egui::Order::Middle, id) } else { ui.layer_id() };
            ctx.set_transform_layer(layer, transform);
        });
    }
    (output, observation)
}

fn blur_host_shapes(output: &egui::FullOutput, omit_markers: bool) -> Vec<String> {
    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if omit_markers && (matches!(shape, egui::Shape::Noop) || matches!(shape, egui::Shape::Callback(cb) if cb.callback.is::<HostMarker>())) {
                return;
            }
            shapes.push(format!("{:?} {shape:?}", clipped.clip_rect));
        });
    }
    shapes
}

#[test]
fn blur_stock_hosts_zero_has_identical_shapes_noops_geometry_and_ids() {
    for host in BLUR_HOSTS {
        let (stock, semantics) = blur_host_fixture(host, 0, egui::pos2(30.0, 35.0), egui::emath::TSTransform::IDENTITY);
        let (off, off_semantics) = blur_host_fixture(host, 1, egui::pos2(30.0, 35.0), egui::emath::TSTransform::IDENTITY);
        assert_eq!(semantics, off_semantics, "{host:?}");
        assert_eq!(blur_host_shapes(&stock, false), blur_host_shapes(&off, false), "no extra shapes, including Noop slots: {host:?}");
    }
}

#[test]
fn blur_stock_window_open_flag_preserves_closed_close_and_reopen_behavior() {
    fn record(mode: u8, omit_markers: bool) -> Vec<(Vec<String>, String)> {
        let ctx = crate::test_support::context();
        let container = Container::for_layout(crate::LayoutMode::Floating, Surface::Feature);
        let frame = container.frame(&ctx, Tokens::get().dialog_body, crate::frame::Side::Left);
        let id = egui::Id::unique("open flag fixture");
        let mut recorded = Vec::new();
        for (index, mut keep) in [false, false, true, true, true, false, false, false, true, true, true].into_iter().enumerate() {
            let initially_open = keep;
            let mut observation = String::new();
            let mut called = false;
            let output = crate::test_support::raw_frame(&ctx, egui::RawInput { time: Some(index as f64), ..Default::default() }, |_| {
                Container::begin_host_windows(&ctx);
                let window = container
                    .window("Open flag fixture")
                    .id(id)
                    .title_bar(false)
                    .collapsible(false)
                    .resizable(false)
                    .scroll(false)
                    .fade_in(false)
                    .fade_out(false)
                    .frame(frame);
                let mut body = |ui: &mut egui::Ui| {
                    called = true;
                    ui.label("Window body");
                    if index == 4 {
                        // Window contains a closable Collapsible even with title/collapse
                        // controls disabled. Target the Window, not that nearer ancestor.
                        ui.close_kind(egui::UiKind::Window);
                    }
                };
                let shown = if mode == 0 {
                    // Compare open windows with stock geometry and close handling;
                    // explicitly closed features skip stock's animated showing.
                    if initially_open { window.open(&mut keep).show(&ctx, &mut body) } else { None }
                } else {
                    // A long-lived builder must accept this frame-local mutable borrow.
                    let window: container::FeatureWindow<'static> = container::FeatureWindow::new(window, id, frame);
                    let window = window.open(&mut keep);
                    if mode == 1 { window.show(&ctx, &mut body) } else { window.show_background(&ctx, Some(host_marker), &mut body) }
                };
                if !initially_open {
                    assert!(shown.is_none(), "initially closed and newly closed windows stay hidden immediately");
                    assert_eq!(Container::host_window_regions(&ctx), Some(Vec::new()), "closed windows publish no geometry");
                }
                if index == 4 {
                    assert!(shown.as_ref().is_some_and(|shown| shown.response.should_close()), "the Window response carries the close request");
                }
                observation = format!("{:?}", (keep, shown.map(|shown| (shown.response.id, shown.response.rect, shown.inner))));
            });
            if !initially_open {
                assert!(!called);
            }
            if index == 4 {
                assert!(!keep, "stock close requests update the caller's flag");
            }
            if index == 10 {
                assert!(called && keep, "the same persistent window can reopen");
            }
            let mut markers = 0;
            for clipped in &output.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if matches!(shape, egui::Shape::Callback(cb) if cb.callback.is::<HostMarker>()) {
                        markers += 1;
                    }
                });
            }
            if !called {
                assert_eq!(markers, 0, "hidden windows emit no marker");
            }
            if mode == 2 && index == 10 {
                assert_eq!(markers, 1, "reopened windows regain their marker");
            }
            recorded.push((blur_host_shapes(&output, omit_markers), observation));
        }
        recorded
    }
    assert_eq!(record(0, false), record(1, false), "zero keeps open stock shapes and Noop counts, with immediate closed visibility");
    assert_eq!(record(0, true), record(2, true), "positive markers preserve close handling, geometry and IDs, with immediate closed visibility");
}

#[test]
fn blur_stock_hosts_marker_precedes_original_chrome_with_semantics_and_clip_intact() {
    for host in BLUR_HOSTS {
        let position = egui::pos2(30.0, 35.0);
        let (stock, semantics) = blur_host_fixture(host, 0, position, egui::emath::TSTransform::IDENTITY);
        let (marked, marked_semantics) = blur_host_fixture(host, 2, position, egui::emath::TSTransform::IDENTITY);
        assert_eq!(semantics, marked_semantics, "bg_color, frame metadata, geometry and persistent IDs: {host:?}");
        assert_eq!(blur_host_shapes(&stock, true), blur_host_shapes(&marked, true), "original shadow/fill/stroke/content: {host:?}");
        let mut marker = None;
        let mut fills = 0;
        let mut callbacks = 0;
        let mut shadows = 0;
        for clipped in &marked.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| match shape {
                egui::Shape::Callback(cb) if cb.callback.is::<HostMarker>() => {
                    let info = cb.callback.downcast_ref::<HostMarker>().unwrap();
                    assert_eq!(info.frame.stroke.width, 2.5);
                    assert_eq!(info.opacity, if matches!(host, BlurHost::Window) { 1.0 } else { 0.75 });
                    marker = Some((cb.rect, clipped.clip_rect, info.frame.corner_radius));
                    callbacks += 1;
                }
                egui::Shape::Rect(rect) if rect.blur_width > 0.0 => {
                    assert!(marker.is_some(), "the marker must also precede the original shadow: {host:?}");
                    shadows += 1;
                }
                egui::Shape::Rect(rect) if marker.is_some_and(|(r, _, _)| r == rect.rect) => {
                    let (_, clip, corners) = marker.unwrap();
                    assert_eq!(rect.corner_radius, corners);
                    assert_eq!(clip, clipped.clip_rect, "use the outer host clip, including padding/border");
                    assert!(clip.contains(rect.rect.center()));
                    fills += 1;
                }
                _ => {}
            });
        }
        assert_eq!(callbacks, 1, "{host:?}");
        assert_eq!(shadows, 1, "{host:?}");
        assert_eq!(fills, 1, "marker before the matching original fill: {host:?}");
    }
}

#[test]
fn blur_stock_hosts_late_scaled_layers_and_moved_windows_keep_final_geometry() {
    let transform = egui::emath::TSTransform { translation: egui::vec2(19.0, -7.0), scaling: 0.75 };
    for host in BLUR_HOSTS {
        for position in [egui::pos2(30.0, 35.0), egui::pos2(-8.0, 135.0)] {
            let (local, _) = blur_host_fixture(host, 2, position, egui::emath::TSTransform::IDENTITY);
            let (moved, _) = blur_host_fixture(host, 2, position, transform);
            let marker = |output: &egui::FullOutput| {
                let mut result = None;
                for clipped in &output.shapes {
                    crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                        if let egui::Shape::Callback(cb) = shape
                            && cb.callback.is::<HostMarker>()
                        {
                            result = Some((cb.rect, clipped.clip_rect));
                        }
                    });
                }
                result.unwrap()
            };
            let (rect, clip) = marker(&local);
            let (moved_rect, moved_clip) = marker(&moved);
            assert_eq!(moved_rect, transform.mul_rect(rect), "{host:?}");
            assert_eq!(moved_clip, transform.mul_rect(clip), "host clipping transforms once: {host:?}");
        }
    }
}

#[test]
fn blur_stock_frame_marker_uses_final_joined_corner_radii() {
    let ctx = crate::test_support::context();
    let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        let host = Container::for_layout(crate::LayoutMode::Docked, Surface::Feature).joined(DockEdges::default());
        let frame = host.frame(ui.ctx(), Tokens::get().dialog_body, crate::frame::Side::Left);
        let bounds = ui.available_rect_before_wrap();
        host.show_frame_background(ui, frame, bounds, Some(host_marker), |ui| {
            ui.allocate_space(egui::vec2(90.0, 40.0));
        });
    });
    let mut matched = false;
    for clipped in &output.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Callback(cb) = shape
                && let Some(marker) = cb.callback.downcast_ref::<HostMarker>()
            {
                assert_eq!(marker.frame.corner_radius, egui::CornerRadius { nw: 0, ne: 0, sw: 0, se: Tokens::get().radius_lg });
                matched = true;
            }
        });
    }
    assert!(matched);
}

#[test]
fn blur_zero_has_no_marker_or_tint_override() {
    let mut state = crate::blur::State::default();
    state.set_radius(0.0).unwrap();
    let ctx = crate::test_support::context();
    let _scope = state.begin(&ctx);
    assert!(!crate::blur::enabled());
    let fill = egui::Color32::from_rgba_unmultiplied(40, 80, 100, 180);
    assert_eq!(crate::blur::panel_fill(fill), fill);
    let original = egui::Shape::rect_filled(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80.0, 40.0)), 9, fill);
    let painter = ctx.layer_painter(egui::LayerId::background());
    let unchanged = crate::blur::decorate(&painter, egui::Frame::NONE.fill(fill), egui::Rect::NOTHING, original.clone());
    assert_eq!(format!("{original:?}"), format!("{unchanged:?}"));
    assert_eq!(state.counters().markers_emitted, 0);
    assert_eq!(state.counters().textures_created, 0);
}

#[test]
fn checkbox_grid_and_close_header_are_clickable() {
    let ctx = crate::test_support::context();
    let (mut first, mut second, mut closed) = (false, true, false);
    let mut draw = |ui: &mut Ui| {
        header(ui, "extrude", "Extrude", || closed = true);
        checkbox_grid(ui, &mut [("First option", &mut first), ("Second option", &mut second)], 2);
    };
    frame(&ctx, vec![], &mut draw);
    let first_pos = registry::handle_at("dialog:First option").unwrap();
    let second_pos = registry::handle_at("dialog:Second option").unwrap();
    assert!((first_pos.y - second_pos.y).abs() < 0.01);
    assert!(second_pos.x > first_pos.x);
    frame(&ctx, pointer(first_pos, true), &mut draw);
    frame(&ctx, pointer(first_pos, false), &mut draw);
    let close = registry::handle_at("dialog:close").unwrap();
    frame(&ctx, pointer(close, true), &mut draw);
    frame(&ctx, pointer(close, false), &mut draw);
    assert!(first && second && closed);
}

#[test]
fn heading_weight_field_surfaces_and_disclosures_follow_tokens_in_both_themes() {
    fn inspect(shape: &egui::Shape, t: Tokens, title: &mut usize, section: &mut usize, fields: &mut usize) {
        match shape {
            egui::Shape::Text(text) => {
                if text.galley.job.text == "3 mm" {
                    assert_eq!(text.galley.job.sections.first().unwrap().format.font_id.family, egui::FontFamily::Monospace);
                }
                if text.galley.job.text == "Fillet" {
                    assert_eq!(text.galley.job.sections.first().unwrap().format.font_id, crate::type_face::semibold(t.font_heading));
                    *title += 1;
                }
                if text.galley.job.text == "OPTIONS" {
                    let format = &text.galley.job.sections.first().unwrap().format;
                    assert_eq!(format.font_id, crate::type_face::semibold(t.font_caption));
                    assert!(format.extra_letter_spacing > 0.0);
                    *section += 1;
                }
            }
            egui::Shape::Rect(rect) if rect.fill == t.control_fill && rect.stroke.width == 1.0 && rect.stroke.color == t.control_border => {
                *fields += 1
            }
            _ => {}
        }
    }
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let ctx = crate::test_support::context();
        ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
        let mut value = "3 mm".to_string();
        let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            ui.set_width(300.0);
            scope(ui, |ui| {
                header(ui, "fillet", "Fillet", || {});
                row(ui, "Radius", |ui| {
                    field(ui, &mut value);
                });
                section(ui, "options", "Options", true, |_| {});
            });
        });
        let (mut title, mut section, mut fields) = (0, 0, 0);
        for shape in &output.shapes {
            crate::test_support::each_shape(&shape.shape, &mut |shape| inspect(shape, Tokens::get(), &mut title, &mut section, &mut fields));
        }
        assert_eq!(registry::rect_of("dialog:header").unwrap().height(), Tokens::get().form_header_height);
        assert_eq!(title, 1, "the semibold heading is painted once");
        assert_eq!(section, 1, "semibold small caps are letter spaced and painted once");
        assert!(fields > 0, "the actual text editor has a token field fill and one pixel border");
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn panel_keeps_actions_and_body_geometry_in_both_layouts() {
    for layout in [crate::LayoutMode::Docked, crate::LayoutMode::Floating] {
        let ctx = crate::test_support::context();
        let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        for _ in 0..3 {
            registry::clear_handles();
            crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
                let side = crate::frame::Side::Right;
                let frame = Panel::feature_frame(&ctx, layout, side);
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let panel = Panel::new("Fillet", egui::Id::unique("gallery_feature"), anchor, vp, side, frame);
                panel.window(&ctx).show(&ctx, |ui| {
                    panel.feature(
                        ui,
                        FeatureOptions {
                            icon: "fillet",
                            title: "Fillet",
                            drag_key: "gallery",
                            moved: egui::Vec2::ZERO,
                            docked: anchor,
                            apply_label: Some("Apply"),
                        },
                        false,
                        true,
                        |ui| {
                            let mut radius = "3 mm".to_owned();
                            row(ui, "Radius", |ui| {
                                field(ui, &mut radius);
                            });
                            ComputeStatus { text: None, busy: false, applying: false }
                        },
                    );
                });
            });
        }
        let header = registry::rect_of("dialog:header").unwrap();
        let body = registry::rect_of("dialog:row:Radius").unwrap();
        let footer = registry::rect_of("dialog:footer").unwrap();
        assert_eq!(header.height(), Tokens::get().form_header_height);
        assert_eq!(body.height(), Tokens::get().control_height);
        assert_eq!(footer.height(), Tokens::get().form_footer_height);
        assert!(body.top() >= header.bottom());
        assert!(footer.top() >= body.bottom());
        assert!(vp.contains_rect(header) && vp.contains_rect(body) && vp.contains_rect(footer));
        assert!(footer.contains(registry::handle_at("dialog:ok").unwrap()));
        assert!(footer.contains(registry::handle_at("dialog:apply").unwrap()));
    }
}

/// One frame of a feature panel with `rows` body rows, the given `placement` published.
fn feature_frame_with(
    ctx: &egui::Context,
    placement: DialogButtons,
    rows: usize,
    valid: bool,
    collapsed: Option<&mut bool>,
    events: Vec<egui::Event>,
) -> (bool, Action) {
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    registry::clear_handles();
    let mut result = (false, Action::None);
    let mut collapsed = collapsed;
    crate::test_support::raw_frame(ctx, egui::RawInput { screen_rect: Some(vp), events, focused: true, ..Default::default() }, |_| {
        placement.publish(ctx);
        let side = crate::frame::Side::Right;
        let frame = Panel::feature_frame(ctx, crate::LayoutMode::Floating, side);
        let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
        let panel = Panel::new("Fillet", egui::Id::unique("top_actions"), anchor, vp, side, frame);
        panel.window(ctx).show(ctx, |ui| {
            let heading = FeatureOptions {
                icon: "fillet",
                title: "Fillet",
                drag_key: "top_actions",
                moved: egui::Vec2::ZERO,
                docked: anchor,
                apply_label: Some("Apply"),
            };
            let body = |ui: &mut Ui| {
                for row_index in 0..rows {
                    text(ui, &format!("Input {row_index}"), Text::Note("row"));
                }
                ComputeStatus { text: None, busy: false, applying: false }
            };
            result = match collapsed.as_deref_mut() {
                Some(collapsed) => panel.feature_collapsible(ui, heading, false, valid, collapsed, body),
                None => panel.feature(ui, heading, false, valid, body),
            };
        });
    });
    result
}

#[test]
fn top_placement_puts_the_actions_in_the_header_row_where_they_stay() {
    let ctx = crate::test_support::context();
    for _ in 0..3 {
        feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, Vec::new());
    }
    let header = registry::rect_of("dialog:header").unwrap();
    assert_eq!(header.height(), Tokens::get().form_header_height);
    assert!(registry::rect_of("dialog:footer").is_none(), "the footer row is gone");
    let (ok, apply, cancel) =
        (registry::rect_of("dialog:ok").unwrap(), registry::rect_of("dialog:apply").unwrap(), registry::rect_of("dialog:cancel").unwrap());
    for (name, rect) in [("ok", ok), ("apply", apply), ("cancel", cancel)] {
        assert!(header.contains_rect(rect), "{name} {rect:?} sits in the header {header:?}");
        assert_eq!(rect.height(), Tokens::get().form_button_height, "{name}");
    }
    assert!(cancel.right() < apply.left() && apply.right() < ok.left(), "the footer's order: Cancel, Apply, then OK at the right");
    assert_eq!(registry::handle_at("dialog:close"), Some(cancel.center()), "Cancel stands in for the close button");
    assert!(registry::handle_at("dialog:OK").is_some() && registry::handle_at("dialog:Cancel").is_some());
    assert!(registry::handle_at("dialog:title").is_some_and(|at| at.x < cancel.left()), "the title drags clear of the buttons");
    assert_eq!(registry::count_of("dialog:ok:enabled"), Some(1.0));

    // More inputs, a longer card: the buttons stay where they were.
    for _ in 0..2 {
        feature_frame_with(&ctx, DialogButtons::Top, 24, true, None, Vec::new());
    }
    assert_eq!(registry::rect_of("dialog:ok"), Some(ok));
    assert_eq!(registry::rect_of("dialog:cancel"), Some(cancel));

    // OK greys out exactly as it does in the footer, and a click on it then does nothing.
    feature_frame_with(&ctx, DialogButtons::Top, 2, false, None, Vec::new());
    assert_eq!(registry::count_of("dialog:ok:enabled"), Some(0.0));
    let at = ok.center();
    feature_frame_with(&ctx, DialogButtons::Top, 2, false, None, crate::test_support::pointer(at, true));
    assert_eq!(feature_frame_with(&ctx, DialogButtons::Top, 2, false, None, crate::test_support::pointer(at, false)).1, Action::None);
    feature_frame_with(&ctx, DialogButtons::Bottom, 2, false, None, Vec::new());
    assert_eq!(registry::count_of("dialog:ok:enabled"), Some(0.0), "the same state at the bottom");

    // The buttons and the keys answer as the footer's do.
    for (target, expected) in [(ok, Action::Ok), (apply, Action::Apply), (cancel, Action::Cancel)] {
        feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, Vec::new());
        feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, crate::test_support::pointer(target.center(), true));
        let clicked = feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, crate::test_support::pointer(target.center(), false));
        assert_eq!(clicked, (false, expected));
    }
    for (key, expected) in [(egui::Key::Escape, Action::Cancel), (egui::Key::Enter, Action::Ok)] {
        feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, Vec::new());
        assert_eq!(feature_frame_with(&ctx, DialogButtons::Top, 2, true, None, crate::test_support::key(key)).1, expected, "{key:?}");
    }
}

/// With no footer to show it, the compute status takes the title's place and the spinner the
/// icon's, until the feature is in; OK stays grey meanwhile, as in the footer.
#[test]
fn top_placement_shows_the_compute_status_in_the_title_row() {
    let ctx = crate::test_support::context();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    let mut output = None;
    for _ in 0..3 {
        registry::clear_handles();
        output = Some(crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
            DialogButtons::Top.publish(&ctx);
            let side = crate::frame::Side::Right;
            let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
            let panel =
                Panel::new("Fillet", egui::Id::unique("top_status"), anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side));
            panel.window(&ctx).show(&ctx, |ui| {
                let heading = FeatureOptions {
                    icon: "fillet",
                    title: "Fillet",
                    drag_key: "top_status",
                    moved: egui::Vec2::ZERO,
                    docked: anchor,
                    apply_label: None,
                };
                panel.feature(ui, heading, true, true, |ui| {
                    text(ui, "Input", Text::Note("row"));
                    ComputeStatus { text: Some("Computing… 3 s".into()), busy: true, applying: true }
                });
            });
        }));
    }
    let texts: Vec<String> = output.iter().flat_map(crate::test_support::text_shapes).map(|shape| shape.galley.job.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "Computing… 3 s"), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "Fillet"), "the status stands in for the title: {texts:?}");
    assert_eq!(registry::count_of("dialog:ok:enabled"), Some(0.0), "OK waits for the feature");
    assert!(registry::rect_of("dialog:header").unwrap().contains_rect(registry::rect_of("dialog:cancel").unwrap()));
}

/// With the buttons in the footer, the busy spinner sits in the footer's row: at its side inset
/// and on the buttons' centre line, not against the card's edge (it used to hang there).
#[test]
fn bottom_placement_puts_the_busy_spinner_in_the_footer_row() {
    let ctx = crate::test_support::context();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    for _ in 0..3 {
        registry::clear_handles();
        crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
            DialogButtons::Bottom.publish(&ctx);
            let side = crate::frame::Side::Right;
            let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
            let panel = Panel::new(
                "Fillet",
                egui::Id::unique("bottom_status"),
                anchor,
                vp,
                side,
                Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side),
            );
            panel.window(&ctx).show(&ctx, |ui| {
                let heading = FeatureOptions {
                    icon: "fillet",
                    title: "Fillet",
                    drag_key: "bottom_status",
                    moved: egui::Vec2::ZERO,
                    docked: anchor,
                    apply_label: None,
                };
                panel.feature(ui, heading, true, true, |ui| {
                    text(ui, "Input", Text::Note("row"));
                    ComputeStatus { text: Some("Computing… 3 s".into()), busy: true, applying: true }
                });
            });
        });
    }
    let spinner = registry::rect_of("dialog:footer:spinner").expect("the spinner shows while busy");
    let actions = registry::rect_of("dialog:footer:actions").unwrap();
    let ok = registry::rect_of("dialog:ok").unwrap();
    assert!(actions.contains_rect(spinner), "{spinner:?} inside the footer row {actions:?}");
    assert!((spinner.left() - actions.left()).abs() < 0.5, "at the footer's inset: {spinner:?} {actions:?}");
    assert!((spinner.center().y - ok.center().y).abs() < 0.5, "on the buttons' line: {spinner:?} {ok:?}");
}

#[test]
fn top_placement_keeps_a_managers_fold_beside_the_actions() {
    let ctx = crate::test_support::context();
    let mut collapsed = false;
    for _ in 0..3 {
        feature_frame_with(&ctx, DialogButtons::Top, 4, true, Some(&mut collapsed), Vec::new());
    }
    let header = registry::rect_of("dialog:header").unwrap();
    let fold = registry::handle_at("dialog:collapse").unwrap();
    let cancel = registry::rect_of("dialog:cancel").unwrap();
    assert!(header.contains(fold) && fold.x < cancel.left(), "{fold:?} left of {cancel:?}");
    assert!(registry::handle_at("dialog:title").is_some_and(|at| at.x < fold.x));
    feature_frame_with(&ctx, DialogButtons::Top, 4, true, Some(&mut collapsed), crate::test_support::pointer(fold, true));
    feature_frame_with(&ctx, DialogButtons::Top, 4, true, Some(&mut collapsed), crate::test_support::pointer(fold, false));
    assert!(collapsed);
    assert_eq!(registry::rect_of("dialog:cancel"), Some(cancel), "folding leaves the buttons in place");
}

#[test]
fn palette_scrolls_short_views_and_retains_its_status_and_action_handles() {
    for layout in [crate::LayoutMode::Docked, crate::LayoutMode::Floating] {
        for height in [125.0, 480.0] {
            let ctx = crate::test_support::context();
            let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, height));
            for _ in 0..3 {
                registry::clear_handles();
                crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
                    let frame = Panel::palette_frame(&ctx, layout);
                    let bottom = vp.bottom() - crate::SHELL_GAP;
                    let panel = Panel::new(
                        "Options",
                        egui::Id::unique("gallery_palette"),
                        egui::pos2(vp.right() - crate::SHELL_GAP, 0.0),
                        vp,
                        crate::frame::Side::Right,
                        frame,
                    );
                    panel.window(&ctx).show(&ctx, |ui| {
                        panel.palette(ui, bottom, 0.0, |ui, part| match part {
                            Part::Header => {
                                status_header(
                                    ui,
                                    "sketch_palette",
                                    "Sketch 1",
                                    StatusHeader { icon: "sketch", text: "Fully constrained", complete: true, fraction: 1.0 },
                                );
                            }
                            Part::Body => {
                                checkbox_row(ui, "snap", "Snap", true);
                            }
                            Part::Footer => {
                                button_pair(
                                    ui,
                                    "sketch_palette",
                                    [false, false],
                                    [
                                        PairButton { key: "look_at", label: "ui.look_at", icon: Some("lookat") },
                                        PairButton { key: "slice", label: "Slice", icon: None },
                                    ],
                                );
                            }
                        });
                    });
                });
            }
            let scroll = registry::rect_of("sketch_palette:options").unwrap();
            assert!(scroll.is_finite() && scroll.is_positive());
            assert!(vp.contains_rect(scroll));
            assert!(registry::handle_at("sketch_palette:toggle:snap").is_some());
            assert!(registry::handle_at("sketch_palette:look_at").is_some());
            assert!(registry::handle_at("sketch_palette:slice").is_some());
        }
    }
}

#[test]
fn wide_tables_remain_bounded_with_pinned_actions_on_small_viewports() {
    for layout in [crate::LayoutMode::Floating, crate::LayoutMode::Docked] {
        for width in [240.0, 640.0, 1200.0] {
            let ctx = crate::test_support::context();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 360.0));
            for _ in 0..3 {
                registry::clear_handles();
                crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(viewport), ..Default::default() }, |_| {
                    let side = crate::frame::Side::Right;
                    let anchor = viewport.right_top();
                    let panel =
                        Panel::new("Table", egui::Id::unique("wide"), anchor, viewport, side, Panel::feature_frame(&ctx, layout, side)).wide();
                    panel.window(&ctx).show(&ctx, |ui| {
                        panel.feature(
                            ui,
                            FeatureOptions {
                                icon: "fillet",
                                title: "Table",
                                drag_key: "wide",
                                moved: egui::Vec2::ZERO,
                                docked: anchor,
                                apply_label: None,
                            },
                            false,
                            true,
                            |ui| {
                                for _ in 0..30 {
                                    text(ui, "Table body", Text::Note("row"));
                                }
                                ComputeStatus { text: None, busy: false, applying: false }
                            },
                        );
                    });
                });
            }
            let header = registry::rect_of("dialog:header").unwrap();
            let footer = registry::rect_of("dialog:footer").unwrap();
            assert!(viewport.expand(1.0).contains_rect(header), "{width}: {header:?}");
            assert!(viewport.expand(1.0).contains_rect(footer), "{width}: {footer:?}");
        }
    }
}

#[test]
fn window_is_one_and_a_half_cards_wide_with_its_actions_in_both_themes() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let ctx = crate::test_support::context();
        let t = Tokens::get();
        let mut action = Action::None;
        for _ in 0..3 {
            registry::clear_handles();
            crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    action = Window::new(egui::Id::unique("prompt_test"), "delete", "Delete")
                        .actions("Delete", "Cancel", Some("Keep"))
                        .show(ui.ctx(), true, |ui| {
                            text(ui, "Three features go with it.", Text::Report("body", false));
                        })
                        .1;
                },
            );
        }
        assert_eq!(action, Action::None);
        let header = registry::rect_of("dialog:header").unwrap();
        let footer = registry::rect_of("dialog:footer").unwrap();
        assert!((header.width() - (t.form_card_width * 1.5 - 2.0)).abs() <= 3.0, "{dark}: {header:?}");
        assert_eq!(header.width(), footer.width());
        assert!(footer.top() > header.bottom());
        let (ok, apply, cancel) =
            (registry::rect_of("dialog:ok").unwrap(), registry::rect_of("dialog:apply").unwrap(), registry::rect_of("dialog:cancel").unwrap());
        assert!(cancel.right() < apply.left() && apply.right() < ok.left(), "Cancel, the third action, then the primary one");
        assert!(footer.contains_rect(ok) && footer.contains_rect(cancel));
        assert!(registry::handle_at("dialog:Keep").is_some() && registry::handle_at("dialog:close").is_some());
    }
    solidcraft_theme::set_dark(previous);
}

/// #33158. Design Properties at 125% on the right edge. Its content can measure
/// half a pixel wider on alternate frames. The title must stay on the same pixel.
#[test]
fn a_right_aligned_window_keeps_its_painted_corner_at_fractional_scale() {
    let scale = 1.25;
    let half_pixel = 0.5 / scale;
    for width in [1024.0, 1120.0] {
        let ctx = crate::test_support::context();
        ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 720.0));
        let id = egui::Id::unique("fractional_window");
        let pivot = egui::Align2::RIGHT_TOP;
        // The remembered left edge is halfway between pixels. At the wider size
        // the right edge runs half a pixel past the screen, so egui moves it in.
        let at = egui::pos2(screen.right(), 40.0);
        let state = egui::containers::AreaState {
            pivot,
            pivot_pos: Some(at + egui::vec2(half_pixel, 0.0)),
            size: Some(egui::vec2(394.0 + half_pixel, 100.0)),
            ..Default::default()
        };
        ctx.memory_mut(|m| m.areas_mut().set_state(egui::LayerId::new(egui::Order::Middle, id), state));
        let mut left = Vec::new();
        for frame in 0..6 {
            let viewport = egui::ViewportInfo { native_pixels_per_point: Some(scale), ..Default::default() };
            let input = egui::RawInput {
                screen_rect: Some(screen),
                viewports: std::iter::once((egui::ViewportId::ROOT, viewport)).collect(),
                ..Default::default()
            };
            registry::clear_handles();
            crate::test_support::raw_frame(&ctx, input, |root| {
                let outer = if frame % 2 == 0 { 394.0 } else { 394.0 + half_pixel };
                let margin = Panel::card_frame(root.ctx()).total_margin().sum().x;
                Window::new(id, "settings", "Design Properties").placed(pivot, at).surface(root.ctx(), false, |ui| {
                    ui.set_width(outer - margin);
                    header(ui, "settings", "Design Properties", || {});
                    (false, Action::None)
                });
            });
            left.push((registry::rect_of("dialog:header").unwrap().left() * scale).round());
        }
        assert!(left.windows(2).all(|pair| pair[0] == pair[1]), "title moved on a {width} pt screen: {left:?}");
    }
}

#[test]
fn escape_closes_a_window_unless_it_keeps_the_card_open() {
    for keep in [false, true] {
        let ctx = crate::test_support::context();
        let mut action = Action::None;
        for frame in 0..3 {
            let events = if frame == 2 { crate::test_support::key(egui::Key::Escape) } else { Vec::new() };
            crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let prompt = Window::new(egui::Id::unique(("prompt_escape", keep)), "settings", "Report").actions("Open", "Close", None);
                    let prompt = if keep { prompt.keep_open_on_escape() } else { prompt };
                    action = prompt
                        .show(ui.ctx(), true, |ui| {
                            text(ui, "A long text the user is editing.", Text::Report("body", false));
                        })
                        .1;
                },
            );
        }
        assert_eq!(action, if keep { Action::None } else { Action::Cancel }, "keep_open_on_escape={keep}");
    }
}

#[test]
fn window_pages_have_shared_metrics_callbacks_and_a_pinned_left_footer_action() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let ctx = crate::test_support::context();
        let mut selected = usize::MAX;
        let mut drawn = 0;
        let pages = [
            WindowPage {
                group: None,
                icon: Icon::Kit("settings"),
                label: "ui.general",
                handle: "test:page:general",
                scroll: true,
                draw: &|ui, state| {
                    *state = 1;
                    text(ui, "General", Text::Inline);
                },
            },
            WindowPage {
                group: None,
                icon: Icon::Kit("orbit"),
                label: "ui.navigation",
                handle: "test:page:navigation",
                scroll: true,
                draw: &|ui, state| {
                    *state = 2;
                    text(ui, "Navigation", Text::Inline);
                },
            },
        ];
        for _ in 0..3 {
            registry::clear_handles();
            crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 800.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    Window::new(ui.scope_id().with("pages"), "settings", "Preferences").cards(3.0).show_pages(
                        ui.ctx(),
                        &mut selected,
                        &pages,
                        &mut drawn,
                        |ui| {
                            button(ui, "Restore defaults", Button::Normal);
                        },
                    );
                },
            );
        }
        assert_eq!((selected, drawn), (1, 2), "hostile page index is bounded before callback dispatch");
        let nav = registry::rect_of("dialog:pages").unwrap();
        let header = registry::rect_of("dialog:header").unwrap();
        let footer = registry::rect_of("dialog:footer").unwrap();
        assert_eq!(nav.width(), 188.0);
        assert_eq!(header.height(), 40.0);
        assert_eq!(footer.height(), 48.0);
        assert_eq!(nav.top(), header.bottom(), "no body inset around navigation");
        assert_eq!(registry::rect_of("test:page:general").unwrap().height(), 32.0);
        assert!(footer.top() >= nav.bottom());
        let left = registry::rect_of("dialog:button::Restore defaults").unwrap();
        let cancel = registry::rect_of("dialog:cancel").unwrap();
        assert!(footer.contains_rect(left) && left.right() < cancel.left());
        let page = registry::handle_at("test:page:general").unwrap();
        for down in [true, false] {
            crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 800.0))),
                    focused: true,
                    events: pointer(page, down),
                    ..Default::default()
                },
                |ui| {
                    Window::new(ui.scope_id().with("pages"), "settings", "Preferences").cards(3.0).show_pages(
                        ui.ctx(),
                        &mut selected,
                        &pages,
                        &mut drawn,
                        |_| {},
                    );
                },
            );
        }
        assert_eq!((selected, drawn), (0, 1), "click dispatches the declared page");
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn page_window_is_as_opaque_as_every_other_window_in_both_themes() {
    // #9078: the Preferences window let the ribbon's labels show through its title bar and search field.
    fn window_fill(pages: bool) -> egui::Color32 {
        let ctx = crate::test_support::context();
        let list = [WindowPage {
            group: None,
            icon: Icon::Kit("settings"),
            label: "ui.general",
            handle: "test:page:general",
            scroll: true,
            draw: &|ui, _: &mut ()| {
                text(ui, "General", Text::Inline);
            },
        }];
        let mut selected = 0;
        let mut output = None;
        for _ in 0..3 {
            registry::clear_handles();
            output = Some(crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 800.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    let window = Window::new(ui.scope_id().with("opaque"), "settings", "Preferences");
                    if pages {
                        window.cards(3.0).show_pages(ui.ctx(), &mut selected, &list, &mut (), |_| {});
                    } else {
                        window.show(ui.ctx(), true, |ui| {
                            text(ui, "Body", Text::Inline);
                        });
                    }
                },
            ));
        }
        let window = registry::rect_of("dialog:window").expect("window rect published");
        let mut fill = None;
        for clipped in output.iter().flat_map(|o| &o.shapes) {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Rect(r) = shape
                    && fill.is_none()
                    && r.blur_width == 0.0
                    && (r.rect.min - window.min).abs().max_elem() <= 0.5
                    && (r.rect.max - window.max).abs().max_elem() <= 0.5
                {
                    fill = Some(r.fill);
                }
            });
        }
        fill.expect("the window frame is painted at the window's rect")
    }
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let t = Tokens::get();
        assert_eq!(t.dialog_body.a(), 255, "{dark}: the window token itself is opaque");
        let plain = window_fill(false);
        assert_eq!(plain, t.dialog_body, "{dark}: a plain window is the opaque dialog body");
        let page = window_fill(true);
        assert_eq!(page.a(), 255, "{dark}: the Preferences page window lets nothing show through");
        assert_eq!(page, plain, "{dark}: the page window has the same fill as every other window");
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn confirm_routes_enter_escape_selected_answers_and_blocks_background_clicks() {
    for (key, valid, selected, expected) in [
        (egui::Key::Enter, true, Action::Ok, Action::Ok),
        (egui::Key::Enter, false, Action::Ok, Action::None),
        (egui::Key::Enter, true, Action::Apply, Action::Apply),
        (egui::Key::Escape, true, Action::Ok, Action::Cancel),
    ] {
        let ctx = crate::test_support::context();
        let mut action = Action::None;
        let mut background = false;
        let mut at = egui::Pos2::ZERO;
        for pass in 0..5 {
            let events = match pass {
                2 => pointer(at, true),
                3 => pointer(at, false),
                4 => crate::test_support::key(key),
                _ => vec![],
            };
            registry::clear_handles();
            crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let button = button(ui, "Background", Button::Normal);
                    at = button.rect.center();
                    background |= button.clicked();
                    action = Confirm::new(ui.scope_id().with("modal"), "status_warning", "Save changes?")
                        .tone(Tone::Warning)
                        .actions("Save", "Cancel", Some("Don't Save"))
                        .secondary_left()
                        .selected(selected)
                        .detail("Sample Plate")
                        .show(ui.ctx(), valid, |ui| {
                            text(ui, "Your changes will be lost.", Text::Report("message", false));
                        })
                        .1;
                },
            );
        }
        assert!(!background, "modal intercepts background pointer events");
        assert_eq!(action, expected, "{key:?}, valid={valid}, selected={selected:?}");
        assert_eq!(registry::rect_of("confirm:disc").unwrap().size(), egui::vec2(36.0, 36.0));
        let (ghost, cancel, primary) =
            (registry::rect_of("dialog:apply").unwrap(), registry::rect_of("dialog:cancel").unwrap(), registry::rect_of("dialog:ok").unwrap());
        assert!(ghost.right() < cancel.left() && cancel.right() < primary.left());
        assert!(registry::rect_of("dialog:note:confirm_detail").is_some());
    }
}

#[test]
fn destructive_confirm_paints_error_primary_with_readable_on_colour_in_both_themes() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let ctx = crate::test_support::context();
        let mut output = None;
        for _ in 0..3 {
            output = Some(crate::test_support::raw_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    Confirm::new(ui.scope_id().with("delete"), "delete", "Delete").tone(Tone::Danger).actions("Delete", "Cancel", None).show(
                        ui.ctx(),
                        true,
                        |ui| {
                            text(ui, "These features will be deleted:", Text::Report("message", false));
                        },
                    );
                },
            ));
        }
        let t = Tokens::get();
        let primary = registry::rect_of("dialog:ok").unwrap();
        let shapes = output.unwrap().shapes;
        let mut painted_fill = false;
        for shape in &shapes {
            crate::test_support::each_shape(&shape.shape, &mut |s| {
                painted_fill |= matches!(s, egui::Shape::Rect(r) if r.rect == primary && r.fill == t.form_error);
            });
        }
        assert!(painted_fill, "{dark}: primary must use form_error");
        let ink = if solidcraft_theme::contrast_ratio(t.on_accent, t.form_error) >= 4.5 { t.on_accent } else { t.tab_on_fill_dark };
        assert!(solidcraft_theme::contrast_ratio(ink, t.form_error) >= 4.5);
        let mut painted_ink = false;
        for shape in &shapes {
            crate::test_support::each_shape(&shape.shape, &mut |s| {
                painted_ink |= matches!(s, egui::Shape::Text(text) if primary.contains(text.pos) && text.galley.job.text == "Delete"
                    && text.galley.job.sections.iter().all(|section| section.format.color == ink));
            });
        }
        assert!(painted_ink, "{dark}: destructive primary text must use readable on-colour");
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn window_footer_is_optional_and_can_contain_only_a_left_action() {
    for left in [false, true] {
        let ctx = crate::test_support::context();
        for _ in 0..3 {
            registry::clear_handles();
            frame(&ctx, vec![], |ui| {
                let window = Window::new(ui.scope_id().with("optional_footer"), "settings", "Preferences").actions("", "", None);
                if left {
                    window.show_with_left(
                        ui.ctx(),
                        true,
                        |_| {},
                        |ui| {
                            button(ui, "Restore defaults", Button::Normal);
                        },
                    );
                } else {
                    window.show(ui.ctx(), true, |_| {});
                }
            });
        }
        assert_eq!(registry::rect_of("dialog:footer").is_some(), left);
        assert_eq!(registry::rect_of("dialog:button::Restore defaults").is_some(), left);
        assert!(registry::handle_at("dialog:ok").is_none() && registry::handle_at("dialog:cancel").is_none());
        assert!(registry::handle_at("dialog:close").is_some());
    }
}

#[test]
fn universal_containers_follow_one_layout_without_changing_transient_surfaces() {
    use crate::{LayoutMode, frame::Side};
    let ctx = crate::test_support::context();
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let t = Tokens::get();
        for surface in [Surface::Panel, Surface::Feature, Surface::Palette, Surface::Chrome] {
            LayoutMode::Floating.publish(&ctx);
            let floating = Container::new(&ctx, surface);
            assert!(floating.floating());
            let floating = floating.frame(&ctx, t.panel, Side::Left);
            assert_ne!(floating.shadow, egui::Shadow::NONE);
            assert!(floating.corner_radius.nw > 0);
            LayoutMode::Docked.publish(&ctx);
            let docked = Container::new(&ctx, surface);
            assert!(!docked.floating());
            assert_eq!(docked.gap(), 0.0);
            let docked = docked.frame(&ctx, t.panel, Side::Left);
            assert_eq!(docked.corner_radius.nw, 0, "{surface:?}: flush with left edge");
            assert_eq!(docked.fill, floating.fill);
            assert_eq!(docked.shadow, egui::Shadow::NONE, "compact surfaces meet their edge without shadows");
        }
        for surface in [
            Surface::ApplicationBar,
            Surface::Window,
            Surface::Popup,
            Surface::Canvas,
            Surface::Toast,
            Surface::Navigation,
            Surface::ViewportStatus,
            Surface::Viewport,
            Surface::InputShield,
        ] {
            LayoutMode::Floating.publish(&ctx);
            let floating = Container::new(&ctx, surface).frame(&ctx, t.panel, Side::Left);
            LayoutMode::Docked.publish(&ctx);
            let docked = Container::new(&ctx, surface).frame(&ctx, t.panel, Side::Left);
            assert_eq!(floating, docked, "{surface:?}: anchored/modal/canvas content never becomes a workspace dock");
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn required_platform_window_keeps_recovery_pending_until_an_explicit_choice() {
    let ctx = crate::test_support::context();
    for _ in 0..3 {
        registry::clear_handles();
        frame(&ctx, vec![], |ui| {
            assert!(!Window::new(ui.scope_id().with("required_recovery"), "restore", "Recover unsaved work?").required().show_body(ui.ctx(), |ui| {
                button(ui, "Recover", Button::Normal);
                button(ui, "Discard", Button::Normal);
            }));
        });
    }
    assert!(registry::handle_at("dialog:close").is_none(), "recovery cannot be dismissed through the header");
    assert!(registry::rect_of("dialog:header").is_some());
    assert!(registry::rect_of("dialog:footer").is_none());
}

/// #9472: a card first laid out while the page is still tiny (a browser canvas not sized yet)
/// grows its body once the page has its size, so the choice stays visible on every page size and
/// scale. The browser's recovery card and the desktop one (with a footer) share this body.
#[test]
fn window_body_buttons_stay_visible_after_the_page_grows_from_nothing() {
    for desktop in [false, true] {
        for ppp in [1.0, 1.5, 2.0] {
            for size in [egui::vec2(2992.0, 1692.0), egui::vec2(1496.0, 846.0), egui::vec2(800.0, 600.0), egui::vec2(320.0, 200.0)] {
                let ctx = crate::test_support::context();
                let mut buttons = Vec::new();
                for page in [egui::Vec2::ZERO, egui::vec2(1.0, 1.0), egui::vec2(300.0, 150.0), size, size, size, size] {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, page);
                    let viewport = egui::ViewportInfo { native_pixels_per_point: Some(ppp), ..Default::default() };
                    let input = egui::RawInput {
                        screen_rect: Some(screen),
                        focused: true,
                        viewports: std::iter::once((egui::ViewportId::ROOT, viewport)).collect(),
                        ..Default::default()
                    };
                    buttons.clear();
                    crate::test_support::raw_frame(&ctx, input, |ui| {
                        let window = Window::new(egui::Id::unique("sc_browser_recovery"), "restore", "Recover unsaved work?");
                        let body = |ui: &mut Ui| {
                            ui.label("“Bracket” had unsaved changes when this page last closed.");
                            ui.horizontal(|ui| {
                                for label in ["Recover", "Discard"] {
                                    let rect = button(ui, label, Button::Normal).rect;
                                    buttons.push((label, rect, ui.clip_rect()));
                                }
                            });
                        };
                        if desktop {
                            window.actions("", "Later", None).show_with_left(ui.ctx(), true, body, |_| {});
                        } else {
                            window.required().show_body(ui.ctx(), body);
                        }
                    });
                }
                let screen = ctx.content_rect();
                assert_eq!(buttons.len(), 2, "desktop {desktop}, {size:?} at {ppp}");
                for (label, rect, clip) in &buttons {
                    assert!(rect.height() > 0.0 && rect.width() > 0.0, "{label}: desktop {desktop}, {size:?} at {ppp}: {rect:?}");
                    assert!(
                        clip.contains_rect(*rect) && screen.contains_rect(*rect),
                        "{label} hidden: desktop {desktop}, {size:?} at {ppp}: {rect:?} clipped to {clip:?} on {screen:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_wrapping_footer_keeps_the_native_actions_at_wide_and_narrow_widths() {
    for (width, stacked) in [(620.0, false), (180.0, true)] {
        let ctx = crate::test_support::context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 250.0));
        let run = |events| {
            registry::clear_handles();
            let mut action = Action::None;
            raw_frame(&ctx, egui::RawInput { screen_rect: Some(screen), events, focused: true, ..Default::default() }, |ui| {
                action = Window::new(egui::Id::unique("wrap_actions"), "update", "Update available")
                    .cards(3.0)
                    .actions("Install and close SolidCraft", "Remind me later", Some("Skip this version"))
                    .wrap_actions()
                    .show(ui.ctx(), true, |ui| {
                        for _ in 0..30 {
                            ui.label("Release note");
                        }
                    })
                    .1;
            });
            action
        };
        for _ in 0..3 {
            run(Vec::new());
        }
        let footer = registry::rect_of("dialog:footer").unwrap();
        let targets = ["dialog:ok", "dialog:apply", "dialog:cancel"].map(|id| registry::rect_of(id).unwrap());
        assert!(screen.contains_rect(footer), "{width}: {footer:?}");
        assert!(targets.iter().all(|target| footer.contains_rect(*target)), "{width}: {targets:?} in {footer:?}");
        if stacked {
            assert!(targets.windows(2).all(|pair| pair[0].bottom() <= pair[1].top()), "{targets:?}");
        } else {
            assert_eq!(footer.height(), Tokens::get().form_footer_height);
            assert!(targets.windows(2).all(|pair| pair[0].left() >= pair[1].right()), "{targets:?}");
        }
        assert_eq!(run(key(egui::Key::Enter)), Action::Ok);
        assert_eq!(run(key(egui::Key::Escape)), Action::Cancel);
    }
}

/// A tool card whose translated Cancel, Apply and Done are wider than the card asks its host for
/// the width their one row needs, and at that width none starts outside the card (#29323);
/// labels that fit leave the card at its design width. The busy spinner keeps its place beside them.
#[test]
fn a_tool_card_asks_for_the_width_its_row_of_footer_actions_needs() {
    for (ok, apply, cancel, wider) in
        [("Done", "Apply", "Cancel", false), ("Finish this operation", "Apply and keep the tool open", "Cancel without applying", true)]
    {
        let ctx = crate::test_support::context();
        let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let design = Tokens::get().form_card_width;
        let grow_key = egui::Id::unique("row_of_actions_grow");
        let asked = || ctx.data(|d| d.get_temp::<f32>(Panel::actions_width_key(grow_key))).unwrap_or(0.0);
        for _ in 0..3 {
            registry::clear_handles();
            let width = design.max(asked());
            crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let frame = Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side);
                let panel = Panel::new("Fillet", egui::Id::unique("row_of_actions"), anchor, vp, side, frame)
                    .actions(ok, cancel)
                    .width(width)
                    .grow_label(grow_key, design);
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading = FeatureOptions {
                        icon: "fillet",
                        title: "Fillet",
                        drag_key: "row_of_actions",
                        moved: egui::Vec2::ZERO,
                        docked: anchor,
                        apply_label: Some(apply),
                    };
                    panel.feature(ui, heading, true, true, |ui| {
                        text(ui, "Input", Text::Note("row"));
                        ComputeStatus { text: None, busy: true, applying: false }
                    });
                });
            });
        }
        assert_eq!(asked() > design, wider, "{ok}: asked for {} of {design}", asked());
        let footer = registry::rect_of("dialog:footer").unwrap();
        let targets = ["dialog:ok", "dialog:apply", "dialog:cancel"].map(|id| registry::rect_of(id).unwrap());
        assert_eq!(footer.height(), Tokens::get().form_footer_height);
        assert!(vp.contains_rect(footer), "{ok}: {footer:?}");
        assert!(targets.iter().all(|target| footer.contains_rect(*target)), "{ok}: {targets:?} in {footer:?}");
        assert!(targets.windows(2).all(|pair| pair[0].left() >= pair[1].right()), "{ok}: {targets:?}");
        let spinner = registry::rect_of("dialog:footer:spinner").unwrap();
        assert!(spinner.left() >= footer.left() && spinner.right() <= targets[2].left(), "{ok}: {spinner:?} beside {targets:?}");
    }
}

#[test]
fn growing_card_width_settles_across_label_lengths_choices_and_display_scales() {
    let t = Tokens::get();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let mut failures = Vec::new();
    for &scale in &[1.0_f32, 1.25, 1.5] {
        for &layout in &[crate::LayoutMode::Floating, crate::LayoutMode::Docked] {
            for &(label_len, choice_len, with_scroll) in
                &[(28usize, 0usize, false), (28, 6, false), (28, 6, true), (8, 18, false), (8, 18, true), (52, 18, false), (18, 48, false)]
            {
                let with_dropdown = choice_len > 0;
                let ctx = crate::test_support::context();
                ctx.options_mut(|o| o.max_passes = 2.try_into().unwrap());
                let window_id =
                    egui::Id::unique(("settle", scale.to_bits(), layout == crate::LayoutMode::Docked, label_len, choice_len, with_scroll));
                let grow_key = window_id.with("label_grow");
                let label_text: String = "A".repeat(label_len);
                let choice_text: String = "B".repeat(choice_len.max(2));
                let mut rects = Vec::new();
                let mut passes_list = Vec::new();
                let mut last_trig = 0.0_f32;
                let mut last_needed = 0.0_f32;
                let mut last_capped = false;
                for _ in 0..10 {
                    let mut input = egui::RawInput { screen_rect: Some(vp), ..Default::default() };
                    input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
                    let mut out = ctx.run_ui(input, |ui| {
                        let ctx = ui.ctx().clone();
                        let label_grow =
                            ctx.data(|d| d.get_temp::<f32>(grow_key)).unwrap_or(0.0).min((vp.width() - t.space_24 - t.form_card_width).max(0.0));
                        let choice_width = ctx.data(|d| d.get_temp::<f32>(Panel::choice_width_key(grow_key))).unwrap_or(0.0);
                        let room = (vp.width() - t.space_24 - t.form_card_width - label_grow).max(0.0);
                        let raw_choice_grow = (choice_width - (t.form_card_width + label_grow)).max(0.0);
                        let choice_cap = t.form_card_width.min(room);
                        last_capped = raw_choice_grow > choice_cap;
                        let choice_grow = raw_choice_grow.min(choice_cap);
                        let width = (t.form_card_width + label_grow + choice_grow).min(vp.width() - t.space_24);
                        let side = crate::frame::Side::Right;
                        let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                        let frame = Panel::feature_frame(&ctx, layout, side);
                        let mut panel = Panel::new("Plugin", window_id, anchor, vp, side, frame)
                            .actions("Run", "Cancel")
                            .width(width)
                            .grow_label(grow_key, t.form_card_width);
                        if with_scroll {
                            panel = panel.body_rows(4.0);
                        }
                        panel.window(&ctx).show(&ctx, |ui| {
                            let heading = FeatureOptions {
                                icon: "fillet",
                                title: "Plugin",
                                drag_key: "settle",
                                moved: egui::Vec2::ZERO,
                                docked: anchor,
                                apply_label: None,
                            };
                            panel.feature(ui, heading, false, true, |ui| {
                                let mut val = "6.00 mm".to_owned();
                                row(ui, &label_text, |ui| field(ui, &mut val));
                                if with_dropdown {
                                    let mut sel = 0usize;
                                    let options = [choice_text.as_str(), "Short"];
                                    let r = choice_row(ui, "Cell shape", "settle_dd", &mut sel, &options);
                                    last_trig = r.rect.width();
                                    last_needed = ContentWidth::dropdown(ui, &options);
                                }
                                if with_scroll {
                                    for k in 0..8 {
                                        let mut s = format!("{k}");
                                        row(ui, &format!("Field {k}"), |ui| field(ui, &mut s));
                                    }
                                }
                                ComputeStatus { text: None, busy: false, applying: false }
                            });
                        });
                    });
                    out.textures_delta.clear();
                    let rect = ctx.memory(|m| m.area_rect(window_id)).unwrap();
                    rects.push(rect);
                    passes_list.push(out.platform_output.num_completed_passes);
                }
                let tail = &rects[3..];
                let w_span =
                    tail.iter().map(|r| r.width()).fold(f32::NEG_INFINITY, f32::max) - tail.iter().map(|r| r.width()).fold(f32::INFINITY, f32::min);
                let x_span =
                    tail.iter().map(|r| r.left()).fold(f32::NEG_INFINITY, f32::max) - tail.iter().map(|r| r.left()).fold(f32::INFINITY, f32::min);
                let multipass = passes_list[3..].iter().any(|&p| p > 1);
                let clipped = with_dropdown && !last_capped && last_trig + 0.01 < last_needed;
                if w_span > 0.01 || x_span > 0.01 || multipass || clipped {
                    failures.push(format!(
                        "scale={scale} layout={layout:?} label={label_len} choice={choice_len} scroll={with_scroll} w_span={w_span:.3} x_span={x_span:.3} passes={:?} trig={last_trig:.2} needed={last_needed:.2}",
                        &passes_list[3..]
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "FAILURES ({}):\n{}", failures.len(), failures.join("\n"));

    // A growing card that starts wide (such as Equation Curve at 2x card width) keeps the wide
    // 104 pt label column and 10 pt gutter for short labels, while a card whose pre-growth row
    // width stays below the wide threshold (such as Frame at form_card_width + 2 * space_24)
    // keeps the compact 70 pt label column and 8 pt gutter.
    for (name, base_width, expected_label, expected_gap) in [
        ("wide_card", t.form_card_width * 2.0, t.form_label_width + t.space_24 + t.space_10, t.space_10),
        ("compact_plus_48", t.form_card_width + t.space_24 * 2.0, t.form_label_width, t.space_8),
    ] {
        let ctx = crate::test_support::context();
        let window_id = egui::Id::unique(("wide_growing_baseline", name));
        let grow_key = window_id.with("label_grow");
        for _ in 0..3 {
            registry::clear_handles();
            let label_grow = ctx.data(|d| d.get_temp::<f32>(grow_key)).unwrap_or(0.0);
            crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let frame = Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side);
                let panel = Panel::new("Wide", window_id, anchor, vp, side, frame)
                    .actions("OK", "Cancel")
                    .width(base_width + label_grow)
                    .grow_label(grow_key, base_width);
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading = FeatureOptions {
                        icon: "fillet",
                        title: "Wide",
                        drag_key: "wide_baseline",
                        moved: egui::Vec2::ZERO,
                        docked: anchor,
                        apply_label: None,
                    };
                    panel.feature(ui, heading, false, true, |ui| {
                        let mut val = "10 mm".to_owned();
                        row(ui, "X", |ui| field(ui, &mut val));
                        ComputeStatus { text: None, busy: false, applying: false }
                    });
                });
            });
        }
        let label_rect = registry::rect_of("dialog:label:X").unwrap();
        let control_rect = registry::rect_of("dialog:control:X").unwrap();
        let gap = control_rect.left() - label_rect.right();
        assert!((label_rect.width() - expected_label).abs() < 0.5, "{name}: expected label {expected_label}, got {}", label_rect.width());
        assert!((gap - expected_gap).abs() < 0.5, "{name}: expected gap {expected_gap}, got {gap}");
    }
}

#[test]
fn adjoining_compact_frames_share_one_stroke_and_only_exposed_corners_round() {
    use crate::DockEdges;
    use crate::{LayoutMode, frame::Side};
    let ctx = crate::test_support::context();
    LayoutMode::Docked.publish(&ctx);
    let t = Tokens::get();
    let browser = Container::new(&ctx, Surface::Panel).joined(DockEdges { left: true, top: true, ..Default::default() });
    let frame = browser.frame(&ctx, t.panel, Side::Left);
    assert_eq!(frame.corner_radius, egui::CornerRadius { nw: 0, ne: 0, sw: 0, se: t.radius_lg });
    let joined = browser.joined(DockEdges { left: true, top: true, bottom: true, ..Default::default() });
    assert_eq!(joined.frame(&ctx, t.panel, Side::Left).corner_radius, egui::CornerRadius::ZERO);
    let a = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(100.0, 60.0));
    let allocation = frame.outer_rect(a);
    let below = egui::Rect::from_min_size(egui::pos2(a.left(), allocation.bottom()), a.size());
    let beside = egui::Rect::from_min_size(egui::pos2(allocation.right(), a.top()), a.size());
    assert_eq!(frame.outer_rect(below).top(), allocation.bottom(), "vertical allocations touch");
    assert_eq!(frame.outer_rect(beside).left(), allocation.right(), "horizontal allocations touch");
    assert_eq!(frame.widget_rect(a).bottom() - frame.stroke.width, frame.widget_rect(below).top(), "one shared horizontal border");
    assert_eq!(frame.widget_rect(a).right() - frame.stroke.width, frame.widget_rect(beside).left(), "one shared vertical border");
}

#[test]
fn compact_tool_sheet_corners_follow_its_right_edge_contact() {
    let ctx = crate::test_support::context();
    crate::LayoutMode::Docked.publish(&ctx);
    let t = Tokens::get();
    let container = Container::new(&ctx, Surface::Feature);
    let frame = container.frame(&ctx, t.dialog_body, crate::frame::Side::Right);
    assert_eq!(container.tool_frame(frame, false).corner_radius, egui::CornerRadius::same(t.radius_lg));
    assert_eq!(container.tool_frame(frame, true).corner_radius, egui::CornerRadius { nw: t.radius_lg, ne: 0, sw: t.radius_lg, se: 0 });
}

#[test]
fn border_hierarchy_reaches_hosts_sections_controls_and_inset_without_new_targets() {
    use egui::{Color32, Stroke};
    use solidcraft_theme::{Borders, InsetBorder};
    for dark in [false, true] {
        let mut t = if dark { Tokens::dark() } else { Tokens::light() };
        t.borders = Borders {
            primary: Some(Stroke::new(4.0, Color32::WHITE)),
            secondary: Some(Stroke::new(2.0, Color32::RED)),
            secondary_dotted: false,
            tertiary: Some(Stroke::new(0.5, Color32::GREEN)),
            container: None,
            bevel: None,
            control: Some(Stroke::new(1.5, Color32::BLUE)),
            primary_inset: Some(InsetBorder { stroke: Stroke::new(0.75, Color32::YELLOW), gap: 3.0 }),
        };
        let _restore = solidcraft_theme::scoped_tokens(t);
        let ctx = crate::test_support::context();
        let mut value = "12 mm".to_string();
        let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            let container = Container::for_layout(crate::LayoutMode::Floating, Surface::Panel);
            let frame = container.frame(ui.ctx(), t.panel, crate::frame::Side::Left).inner_margin(12);
            let bounds = ui.max_rect();
            container.show_frame(ui, frame, bounds, |ui| {
                ui.set_width(280.0);
                scope(ui, |ui| {
                    header(ui, "box", "Box", || {});
                    row(ui, "Width", |ui| {
                        field(ui, &mut value);
                    });
                    ui.separator();
                });
            });
        });
        let mut found = [false; 5];
        for shape in &output.shapes {
            crate::test_support::each_shape(&shape.shape, &mut |shape| {
                let stroke = match shape {
                    egui::Shape::Rect(rect) => Some(rect.stroke),
                    egui::Shape::LineSegment { stroke, .. } => Some(*stroke),
                    _ => None,
                };
                if let Some(stroke) = stroke {
                    for (index, expected) in [
                        t.borders.primary.unwrap(),
                        t.borders.secondary.unwrap(),
                        t.borders.tertiary.unwrap(),
                        t.borders.control.unwrap(),
                        t.borders.primary_inset.unwrap().stroke,
                    ]
                    .iter()
                    .enumerate()
                    {
                        found[index] |= stroke == *expected;
                    }
                }
            });
        }
        assert!(found.into_iter().all(|v| v), "missing role: {found:?}");
        for layout in [crate::LayoutMode::Floating, crate::LayoutMode::Docked] {
            for surface in [
                Surface::Panel,
                Surface::Chrome,
                Surface::Feature,
                Surface::Palette,
                Surface::Window,
                Surface::Popup,
                Surface::Toast,
                Surface::Navigation,
            ] {
                let frame = Container::for_layout(layout, surface).frame(&ctx, t.panel, crate::frame::Side::Left);
                assert_eq!(frame.stroke, t.borders.primary.unwrap(), "{layout:?} {surface:?}");
                assert!(frame.total_margin().sum().is_finite());
            }
        }
    }
}

#[test]
fn inset_border_skips_tiny_or_invalid_surfaces_and_keeps_dock_contacts_square() {
    let mut t = Tokens::dark();
    t.borders.primary = Some(egui::Stroke::new(4.0, egui::Color32::WHITE));
    t.borders.primary_inset = Some(solidcraft_theme::InsetBorder { stroke: egui::Stroke::new(4.0, egui::Color32::YELLOW), gap: 12.0 });
    let _restore = solidcraft_theme::scoped_tokens(t);
    let ctx = crate::test_support::context();
    let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        let frame =
            Container::for_layout(crate::LayoutMode::Docked, Surface::Panel).joined(DockEdges::ALL).frame(&ctx, t.panel, crate::frame::Side::Left);
        assert_eq!(frame.corner_radius, egui::CornerRadius::ZERO);
        assert_eq!(frame.outer_margin.left, -4);
        for rect in [egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(20.0, 20.0)), egui::Rect::NOTHING] {
            Container::paint_inset(ui.painter(), rect, frame);
        }
    });
    for shape in &output.shapes {
        crate::test_support::each_shape(&shape.shape, &mut |s| {
            if let egui::Shape::Rect(rect) = s {
                assert_ne!(rect.stroke.color, egui::Color32::YELLOW);
            }
        });
    }
}

#[test]
fn menu_companion_is_visible_in_frame_padding_and_bounded_by_its_surface() {
    let mut t = Tokens::dark();
    t.borders.primary = Some(egui::Stroke::new(2.0, egui::Color32::WHITE));
    t.borders.primary_inset = Some(solidcraft_theme::InsetBorder { stroke: egui::Stroke::new(0.75, egui::Color32::YELLOW), gap: 3.0 });
    let _restore = solidcraft_theme::scoped_tokens(t);
    let ctx = crate::test_support::context();
    let mut surface = egui::Rect::NOTHING;
    let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        surface = Menu::show_frame(ui, Menu::frame(), |ui| {
            ui.set_width(200.0);
            ui.label("New Design");
            Menu::separator(ui);
            ui.label("Open");
        })
        .response
        .rect;
    });
    let mut found = false;
    for clipped in &output.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Rect(rect) = shape
                && rect.stroke.color == egui::Color32::YELLOW
            {
                found = true;
                assert!(surface.contains_rect(rect.rect));
                assert!(clipped.clip_rect.contains_rect(rect.rect));
                assert!((rect.rect.left() - surface.left() - 5.0).abs() < 0.01);
            }
        });
    }
    assert!(found, "the companion must be painted outside the menu content clip");
}

#[test]
fn bevel_lighting_reverses_for_fields_and_pressed_buttons_without_changing_geometry() {
    use egui::{Color32, Pos2, Rect};
    let mut t = Tokens::light();
    let bevel = solidcraft_theme::Bevel {
        width: 1.0,
        highlight: Color32::WHITE,
        light: Color32::LIGHT_GRAY,
        shadow: Color32::GRAY,
        dark_shadow: Color32::BLACK,
    };
    t.borders.bevel = Some(bevel);
    t.control_radius = 0;
    let _restore = solidcraft_theme::scoped_tokens(t);
    let ctx = crate::test_support::context();
    let mut button_rect = Rect::NOTHING;
    let mut field_rect = Rect::NOTHING;
    let mut text = "12 mm".to_string();
    let mut draw = |ui: &mut Ui| {
        ui.set_width(240.0);
        scope(ui, |ui| {
            button_rect = button(ui, "Review", Button::Normal).rect;
            field_rect = cell_editor(ui, egui::Id::unique("bevel-field"), &mut text, "", false).rect;
        });
    };
    fn top_color(output: &egui::FullOutput, rect: Rect, inset: f32) -> Color32 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points: [a, b], stroke }
                    if (a.y - rect.top() - inset).abs() < 0.01 && (b.y - a.y).abs() < 0.01 && a.x >= rect.left() && b.x <= rect.right() =>
                {
                    Some(stroke.color)
                }
                _ => None,
            })
            .expect("horizontal bevel edge")
    }
    let raised = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), &mut draw);
    assert_eq!(top_color(&raised, button_rect, 0.5), bevel.highlight);
    assert_eq!(top_color(&raised, field_rect, 1.5), bevel.shadow);
    let original_rect = button_rect;
    let mut draw = |ui: &mut Ui| {
        ui.set_width(240.0);
        scope(ui, |ui| {
            button_rect = button(ui, "Review", Button::Normal).rect;
            cell_editor(ui, egui::Id::unique("bevel-field"), &mut text, "", false);
        });
    };
    let down = crate::test_support::raw_frame(
        &ctx,
        egui::RawInput { events: crate::test_support::pointer(original_rect.center(), true), ..Default::default() },
        &mut draw,
    );
    assert_eq!(button_rect, original_rect);
    assert_eq!(top_color(&down, button_rect, 0.5), bevel.shadow);
    let tiny = Rect::from_min_size(Pos2::ZERO, egui::vec2(2.0, 2.0));
    let output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| bevel.paint(ui.painter(), tiny, 0, false, true));
    assert!(!output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment { .. })));
}

/// A left-anchored panel in a view that came out inside out keeps an anchor instead of
/// panicking in `f32::clamp`, as the layout beside it did in #9492.
#[test]
fn a_left_panel_in_an_inside_out_view_keeps_an_anchor() {
    let ctx = crate::test_support::context();
    let inside_out = egui::Rect::from_min_max(egui::pos2(264.1875, 40.0), egui::pos2(159.0, 600.0));
    let panel = super::Panel::new(
        "Panel",
        egui::Id::unique("inside_out_panel"),
        egui::pos2(200.0, 80.0),
        inside_out,
        crate::frame::Side::Left,
        egui::Frame::NONE,
    );
    let anchor = panel.bounded_anchor(&ctx);
    assert!(anchor.x.is_finite() && anchor.y.is_finite(), "{anchor:?}");
}

/// Cards for a column, in the shape a host measures them: content height and minimum height.
fn stack_cards(spec: &[(f32, f32)]) -> Vec<StackCard> {
    spec.iter().map(|&(content, minimum)| StackCard { content, minimum }).collect()
}

/// Places a stack and checks what must hold for every host: inside the column, never overlapping,
/// a floor kept unless the card is folded, and an honest `scrolls`.
fn checked_stack(column: egui::Rect, cards: &[StackCard]) -> Vec<StackSlot> {
    let slots = Panel::stack_bounds(column, cards);
    assert_eq!(slots.len(), cards.len(), "one rect per card");
    let mut previous: Option<egui::Rect> = None;
    for (i, (slot, card)) in slots.iter().zip(cards).enumerate() {
        assert_eq!(slot.rect.width(), column.width(), "card {i} spans the column");
        assert!(slot.rect.top().is_finite() && slot.rect.bottom().is_finite(), "card {i} is drawn at a finite height");
        assert!(slot.rect.top() >= column.top() - 0.01, "card {i} starts {} above the column", column.top() - slot.rect.top());
        assert!(slot.rect.bottom() <= column.bottom() + 0.01, "card {i} ends {} below the column", slot.rect.bottom() - column.bottom());
        if let Some(above) = previous {
            assert!(slot.rect.top() >= above.bottom() - 0.01, "card {i} overlaps the card above it");
        }
        if !slot.folded {
            assert!(slot.rect.height() >= card.minimum - 0.01, "card {i} is {} high, below its minimum {}", slot.rect.height(), card.minimum);
        }
        assert_eq!(slot.scrolls, card.content > slot.rect.height() + 0.5, "card {i} must report whether it scrolls");
        previous = Some(slot.rect);
    }
    slots
}

/// With room for every card, each one gets exactly its content height: nothing scrolls and nothing
/// folds, for two, three and five cards.
#[test]
fn stacked_cards_share_a_tall_column_by_their_content() {
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1400.0));
    for spec in [
        &[(120.0, 60.0), (200.0, 60.0)][..],
        &[(120.0, 60.0), (200.0, 60.0), (80.0, 60.0)][..],
        &[(120.0, 60.0), (200.0, 60.0), (80.0, 60.0), (90.0, 60.0), (150.0, 60.0)][..],
    ] {
        let cards = stack_cards(spec);
        let slots = checked_stack(column, &cards);
        for (i, (slot, card)) in slots.iter().zip(&cards).enumerate() {
            assert_eq!(slot.rect.height(), card.content, "card {i} is given exactly what its content needs");
            assert!(!slot.scrolls && !slot.folded, "card {i} fits, so it neither scrolls nor folds");
        }
    }
}

/// With room for the minimums but not for every content, every card keeps its minimum and says it
/// scrolls, and the space left over goes to the card that lacks the most.
#[test]
fn stacked_cards_share_a_short_column_down_to_their_minimums() {
    let t = Tokens::get();
    let cards = stack_cards(&[(400.0, 80.0), (300.0, 60.0), (200.0, 40.0)]);
    let height = 80.0 + 60.0 + 40.0 + t.space_8 * 2.0 + 60.0;
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, height));
    let slots = checked_stack(column, &cards);
    for (i, slot) in slots.iter().enumerate() {
        assert!(slot.scrolls && !slot.folded, "card {i} scrolls, it is not folded");
    }
    assert!(slots[0].rect.height() > slots[1].rect.height(), "the card that lacks most gets most");
    assert!(slots[0].rect.height() > 80.0 && slots[2].rect.height() > 40.0, "the spare goes to the cards that lack room");
}

/// A column too short for every minimum folds the lowest cards to their header, and keeps the ones
/// above at their minimum, without ever overlapping.
#[test]
fn stacked_cards_fold_to_their_header_when_the_column_cannot_hold_every_minimum() {
    let t = Tokens::get();
    let cards = stack_cards(&[(300.0, 120.0), (300.0, 120.0), (300.0, 120.0), (300.0, 120.0)]);
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 2.0 * 120.0 + t.form_header_height + t.space_8 * 3.0));
    let slots = checked_stack(column, &cards);
    assert_eq!(slots.iter().filter(|slot| slot.folded).count(), 3, "three of the four cards have to fold");
    assert!(!slots[0].folded, "the top card keeps its minimum");
    assert!(slots[1].folded && slots[2].folded && slots[3].folded, "the lowest cards fold first");
    for slot in slots.iter().filter(|slot| slot.folded) {
        assert!(slot.rect.height() <= t.form_header_height + 0.01, "a folded card is its header high");
    }
}

/// A column too short even for the headers still gives finite, ordered rects that stay inside it,
/// and nothing panics on nonsense measurements.
#[test]
fn stacked_cards_degrade_to_finite_rects_and_never_overlap() {
    let cards = stack_cards(&[(300.0, 120.0), (300.0, 120.0), (300.0, 120.0)]);
    for height in [120.0, 40.0, 0.0] {
        let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, height));
        let slots = checked_stack(column, &cards);
        assert!(slots.iter().all(|slot| slot.folded), "nothing fits at {height}: every card folds");
    }
    // Un rect invertido no es un sitio donde dibujar: se trata como vacio, sin panic ni rects sueltos.
    let inverted = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, -50.0));
    for slot in Panel::stack_bounds(inverted, &cards) {
        assert!(slot.rect.height() == 0.0 && slot.rect.top() == inverted.top(), "an inverted column holds nothing");
    }
    assert!(Panel::stack_bounds(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0)), &[]).is_empty());
    let nonsense = stack_cards(&[(f32::NAN, -10.0), (f32::INFINITY, f32::NAN)]);
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, f32::NAN));
    for slot in Panel::stack_bounds(column, &nonsense) {
        assert!(slot.rect.top().is_finite() && slot.rect.height().is_finite(), "a nonsense measurement still draws somewhere finite");
    }
}

/// A dialog body running on past its viewport fades out at the end that has more, so a field cut
/// by the header or the footer reads as scrollable; a body that fits has no fade.
#[test]
fn feature_body_fades_out_only_where_content_runs_on() {
    /// (fade at the top, fade at the bottom) after `wheel` points of scrolling down.
    fn fades(rows: usize, wheel: f32) -> (bool, bool) {
        fn walk(shape: &egui::Shape, found: &mut (bool, bool)) {
            match shape {
                egui::Shape::Vec(all) => all.iter().for_each(|shape| walk(shape, found)),
                egui::Shape::Mesh(mesh) => {
                    let clear = |want: bool| mesh.vertices.iter().filter(move |v| (v.color == egui::Color32::TRANSPARENT) == want).map(|v| v.pos.y);
                    if let (Some(clear_y), Some(fill_y)) = (clear(true).reduce(f32::min), clear(false).reduce(f32::min)) {
                        // A bottom fade runs from clear at its top to the card colour below.
                        if clear_y < fill_y { found.1 = true } else { found.0 = true }
                    }
                }
                _ => {}
            }
        }
        let ctx = crate::test_support::context();
        let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 300.0));
        let over = egui::pos2(vp.right() - 80.0, vp.center().y);
        let mut output = None;
        for frame in 0..12 {
            registry::clear_handles();
            let events = if frame >= 3 && wheel > 0.0 {
                vec![
                    egui::Event::PointerMoved(over),
                    egui::Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -wheel / 9.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    },
                ]
            } else {
                Vec::new()
            };
            let input = egui::RawInput { screen_rect: Some(vp), time: Some(f64::from(frame) * 0.1), events, ..Default::default() };
            output = Some(crate::test_support::raw_frame(&ctx, input, |_| {
                DialogButtons::Bottom.publish(&ctx);
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let panel =
                    Panel::new("Hole", egui::Id::unique("fade"), anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side));
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading = FeatureOptions {
                        icon: "fillet",
                        title: "Hole",
                        drag_key: "fade",
                        moved: egui::Vec2::ZERO,
                        docked: anchor,
                        apply_label: None,
                    };
                    panel.feature(ui, heading, true, true, |ui| {
                        for _ in 0..rows {
                            text(ui, "Input", Text::Note("row"));
                        }
                        ComputeStatus { text: None, busy: false, applying: false }
                    });
                });
            }));
        }
        let mut found = (false, false);
        output.unwrap().shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut found));
        found
    }
    assert_eq!(fades(1, 0.0), (false, false), "short content has no fade");
    assert_eq!(fades(40, 0.0), (false, true), "at the top, long content fades out above the footer only");
    assert_eq!(fades(40, 200.0), (true, true), "scrolled part way, it fades out at both ends");
    assert_eq!(fades(40, 10_000.0), (true, false), "at the end, it fades out below the header only");
}

/// One frame with a docked dialog keyed "k" shown or not; returns its offset that frame.
fn dock_frame(ctx: &egui::Context, shown: bool) -> egui::Vec2 {
    let mut offset = egui::Vec2::ZERO;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        offset = crate::frame::dock_offset(ui.ctx(), "k");
        if shown {
            crate::frame::note_dock_shown(ui.ctx(), "k");
        }
    });
    out.textures_delta.clear();
    offset
}

/// A dialog dragged off its dock stays there while open; the next one opens docked.
#[test]
fn a_dragged_dialog_stays_while_open_and_the_next_opens_docked() {
    let ctx = egui::Context::default();
    let to = egui::vec2(-240.0, 130.0);
    assert_eq!(dock_frame(&ctx, true), egui::Vec2::ZERO);
    crate::frame::set_dock_offset(&ctx, "k", to);
    assert_eq!(dock_frame(&ctx, true), to, "kept while open");
    assert_eq!(dock_frame(&ctx, true), to);
    dock_frame(&ctx, false);
    assert_eq!(dock_frame(&ctx, true), egui::Vec2::ZERO, "the next dialog opens docked");
    assert_eq!(dock_frame(&ctx, true), egui::Vec2::ZERO, "and stays docked");
}

/// One frame with opening `opened` of a docked dialog keyed "k" shown or not; returns its offset
/// that frame.
fn owned_dock_frame(ctx: &egui::Context, opened: Option<u64>) -> egui::Vec2 {
    let mut offset = egui::Vec2::ZERO;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        if let Some(opened) = opened {
            offset = crate::frame::dock_offset_of(ui.ctx(), "k", opened);
            crate::frame::note_dock_shown(ui.ctx(), "k");
        }
    });
    out.textures_delta.clear();
    offset
}

/// #22388: a dragged dialog's place belongs to that opening of it. Closed and replaced by another
/// on the very next frame, the next opens docked; the same one not drawn for a frame while it
/// stays open keeps its place.
#[test]
fn a_dialog_replaced_on_the_next_frame_opens_docked_and_one_hidden_a_frame_stays() {
    let ctx = egui::Context::default();
    let to = egui::vec2(-240.0, 130.0);
    assert_eq!(owned_dock_frame(&ctx, Some(1)), egui::Vec2::ZERO);
    crate::frame::set_dock_offset(&ctx, "k", to);
    assert_eq!(owned_dock_frame(&ctx, Some(1)), to, "kept while open");
    owned_dock_frame(&ctx, None);
    assert_eq!(owned_dock_frame(&ctx, Some(1)), to, "hidden a frame while open, it keeps its place");
    assert_eq!(owned_dock_frame(&ctx, Some(2)), egui::Vec2::ZERO, "the next dialog, on the very next frame, opens docked");
    assert_eq!(owned_dock_frame(&ctx, Some(2)), egui::Vec2::ZERO, "and stays docked");
    crate::frame::set_dock_offset(&ctx, "k", to);
    assert_eq!(owned_dock_frame(&ctx, Some(2)), to, "dragged, it stays");
    // The plain key still forgets an offset once nothing was drawn for a frame.
    owned_dock_frame(&ctx, None);
    owned_dock_frame(&ctx, None);
    assert_eq!(dock_frame(&ctx, true), egui::Vec2::ZERO);
}

/// A page window grows to show its whole page list when the screen has room: with a page low in
/// the list open, the first page's row is still inside the list, so a click on it reaches it.
#[test]
fn a_page_window_shows_its_whole_list_when_the_screen_has_room() {
    let ctx = crate::test_support::context();
    let draw = |ui: &mut Ui, _: &mut ()| {
        text(ui, "Body", Text::Inline);
    };
    let handles: Vec<String> = (0..20).map(|i| format!("test:page:{i}")).collect();
    let list: Vec<WindowPage<'_, ()>> = handles
        .iter()
        .enumerate()
        .map(|(i, handle)| WindowPage {
            group: (i % 4 == 1).then_some("prefs.input"),
            icon: Icon::Kit("settings"),
            label: "ui.general",
            handle,
            scroll: true,
            draw: &draw,
        })
        .collect();
    let mut selected = list.len() - 2;
    for _ in 0..4 {
        registry::clear_handles();
        crate::test_support::raw_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                Window::new(ui.scope_id().with("tall"), "settings", "Preferences").page_rows(24.0).show_pages(
                    ui.ctx(),
                    &mut selected,
                    &list,
                    &mut (),
                    |_| {},
                );
            },
        );
    }
    let pages = registry::rect_of("dialog:pages").expect("the page list is published");
    for handle in [&handles[0], &handles[19]] {
        let row = registry::rect_of(handle).expect("every page row is published");
        assert!(pages.contains_rect(row), "{handle} at {row:?} is inside the list {pages:?}");
    }
}

/// What a card reports it wanted beyond its room (`Panel::wanted_height`, which places a card
/// docked by its bottom edge): the body the room cut off; nothing for a body held to a set height
/// or row count, which hides the rest by design; nothing once the card is folded.
#[test]
fn a_card_wants_only_the_height_its_room_cut_off() {
    let ctx = crate::test_support::context();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 300.0));
    let side = crate::frame::Side::Right;
    let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
    let id = egui::Id::unique("wanted_height");
    let draw = |shape: &dyn Fn(Panel<'static>) -> Panel<'static>, collapsed: bool| {
        for _ in 0..3 {
            crate::test_support::raw_frame(&ctx, egui::RawInput { screen_rect: Some(vp), ..Default::default() }, |_| {
                let panel = shape(Panel::new("Hole", id, anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side)));
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading =
                        FeatureOptions { icon: "hole", title: "Hole", drag_key: "", moved: egui::Vec2::ZERO, docked: anchor, apply_label: None };
                    let mut folded = collapsed;
                    panel.feature_collapsible(ui, heading, false, true, &mut folded, |ui| {
                        for row in 0..40 {
                            text(ui, &format!("Row {row}"), Text::Note("row"));
                        }
                        ComputeStatus { text: None, busy: false, applying: false }
                    });
                });
            });
        }
        Panel::wanted_height(&ctx, id)
    };
    assert!(draw(&|p| p, false) > 100.0, "a long body in a short room wants the rest");
    assert_eq!(draw(&|p| p, true), 0.0, "folded, it wants nothing");
    assert!(draw(&|p| p, false) > 100.0);
    assert_eq!(draw(&|p| p.body_height(Some(80.0)), false), 0.0, "a body held to a set height");
    assert_eq!(draw(&|p| p.body_rows(3.0), false), 0.0, "a body held to a row count");
}

/// A message between the form and the buttons (#39149) takes its height from the form, never from
/// the buttons, scrolls when it needs more than three fifths of the room, takes none while it says nothing,
/// and leaves the field being typed in in view.
#[test]
fn feature_notice_stays_between_the_form_and_its_buttons() {
    const ROW: f32 = 28.0;
    let ctx = crate::test_support::context();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
    let last_in_view = egui::Id::unique("notice_test_field");
    let draw = |message: f32| {
        let field = std::cell::Cell::new(egui::Rect::NOTHING);
        for frame in 0..30 {
            registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(vp), time: Some(f64::from(frame) * 0.1), ..Default::default() };
            let _ = crate::test_support::raw_frame(&ctx, input, |_| {
                DialogButtons::Bottom.publish(&ctx);
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let panel =
                    Panel::new("Hole", egui::Id::unique("notice"), anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side));
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading = FeatureOptions {
                        icon: "fillet",
                        title: "Hole",
                        drag_key: "notice",
                        moved: egui::Vec2::ZERO,
                        docked: anchor,
                        apply_label: None,
                    };
                    let form = |ui: &mut egui::Ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for row in 0..20 {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(100.0, ROW), egui::Sense::hover());
                            if row == 8 {
                                ui.interact(rect, last_in_view, egui::Sense::click()).request_focus();
                                field.set(rect);
                            }
                        }
                        ComputeStatus { text: None, busy: false, applying: false }
                    };
                    let notice = |ui: &mut egui::Ui, _new: bool| {
                        if message > 0.0 {
                            ui.allocate_exact_size(egui::vec2(ui.available_width(), message), egui::Sense::hover());
                        }
                    };
                    let keyed = (egui::IdSalt::new("test"), notice);
                    panel.feature_with_notice(ui, heading, (false, true), None, form, keyed, None::<(f32, fn(&mut egui::Ui))>);
                });
            });
        }
        let rect = |name: &str| registry::rect_of(name);
        (rect("dialog:body:viewport").unwrap(), rect("dialog:notice"), rect("dialog:ok").unwrap(), field.get())
    };
    let (form, none, ok, field) = draw(0.0);
    assert_eq!(none, None, "no message, no room");
    assert!(form.contains_rect(field), "{field:?} in {form:?}");
    let (short, notice, below, field) = draw(100.0);
    let notice = notice.expect("the message");
    assert_eq!(below, ok, "the buttons stay where they are");
    assert!(short.bottom() <= notice.top() && notice.bottom() <= ok.top(), "{notice:?} between {short:?} and {ok:?}");
    assert!((notice.height() - 100.0 - Tokens::get().space_12).abs() < 1.0, "the whole message shows: {notice:?}");
    assert!(short.contains_rect(field), "the field in use stays in view: {field:?} in {short:?}");
    let (rest, notice, below, _) = draw(2000.0);
    let notice = notice.expect("the message");
    assert_eq!(below, ok, "a long one does not push the buttons either");
    assert!(notice.height() <= form.height() * 0.6 + 1.0 && rest.height() >= form.height() * 0.3, "{notice:?} and {rest:?} of {form:?}");
    assert_eq!(draw(0.0).0, form, "gone, the form has its room back");
}

/// A long message that was scrolled down gives way to another one, which starts at its top; the
/// same one stays where it was scrolled to (#39149). egui saves scroll states, so the messages
/// share theirs instead of leaving one each behind.
#[test]
fn another_feature_notice_starts_at_its_top() {
    let ctx = crate::test_support::context();
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
    let time = std::cell::Cell::new(0.0);
    // Where `message` starts and the place it shows in, after the wheel turned over `wheel`.
    let draw = |message: &str, wheel: Option<egui::Pos2>| {
        let top = std::cell::Cell::new(0.0);
        for frame in 0..12 {
            registry::clear_handles();
            time.set(time.get() + 0.1);
            let events = match wheel.filter(|_| frame < 3) {
                Some(over) => vec![
                    egui::Event::PointerMoved(over),
                    egui::Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -40.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    },
                ],
                None => Vec::new(),
            };
            let input = egui::RawInput { screen_rect: Some(vp), time: Some(time.get()), events, ..Default::default() };
            let _ = crate::test_support::raw_frame(&ctx, input, |_| {
                DialogButtons::Bottom.publish(&ctx);
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let panel =
                    Panel::new("Hole", egui::Id::unique("another"), anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side));
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading = FeatureOptions {
                        icon: "fillet",
                        title: "Hole",
                        drag_key: "another",
                        moved: egui::Vec2::ZERO,
                        docked: anchor,
                        apply_label: None,
                    };
                    let form = |ui: &mut egui::Ui| {
                        ui.allocate_exact_size(egui::vec2(100.0, 600.0), egui::Sense::hover());
                        ComputeStatus { text: None, busy: false, applying: false }
                    };
                    let notice = |ui: &mut egui::Ui, _new: bool| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 2000.0), egui::Sense::hover());
                        top.set(rect.top());
                    };
                    let keyed = (egui::IdSalt::new(message), notice);
                    panel.feature_with_notice(ui, heading, (false, true), None, form, keyed, None::<(f32, fn(&mut egui::Ui))>);
                });
            });
        }
        (top.get(), registry::rect_of("dialog:notice").expect("the message"))
    };
    let states = || ctx.data(|d| d.count::<egui::scroll_area::State>());
    let (start, place) = draw("first", None);
    assert!((start - place.top()).abs() < 1.0, "it starts at {start} in {place:?}");
    let kept = states();
    let (scrolled, _) = draw("first", Some(place.center()));
    assert!(scrolled < start - 50.0, "the wheel scrolls it: {scrolled} from {start}");
    assert!((draw("first", None).0 - scrolled).abs() < 1.0, "the same message stays there");
    for message in ["second", "first"] {
        assert!((draw(message, None).0 - start).abs() < 1.0, "the {message} message starts at its top");
        draw(message, Some(place.center()));
    }
    assert_eq!(states(), kept, "no scroll state is left behind for each message");
}

/// A value typed in its box in the view leaves the form without the keyboard. A message then keeps
/// the field the host names in view, if the message is what covers it (#39149): a field below the
/// form's room, or none named, scrolls nothing. A remedy the host names shows wherever it is.
#[test]
fn a_feature_notice_keeps_the_field_typed_elsewhere_in_view() {
    const ROW: f32 = 28.0;
    let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
    // The named row, whether it is a remedy, and whether it shows without the message and with it.
    for (named, remedy, before, scrolls) in [
        (Some(8), false, true, true),
        (Some(15), false, false, false),
        (None, false, false, false),
        (Some(8), true, true, true),
        (Some(15), true, false, true),
    ] {
        let ctx = crate::test_support::context();
        let draw = |message: f32| {
            let field = std::cell::Cell::new(egui::Rect::NOTHING);
            for frame in 0..30 {
                registry::clear_handles();
                let input = egui::RawInput { screen_rect: Some(vp), time: Some(f64::from(frame) * 0.1), ..Default::default() };
                let _ = crate::test_support::raw_frame(&ctx, input, |_| {
                    DialogButtons::Bottom.publish(&ctx);
                    let side = crate::frame::Side::Right;
                    let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                    let panel = Panel::new(
                        "Hole",
                        egui::Id::unique("named"),
                        anchor,
                        vp,
                        side,
                        Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side),
                    );
                    panel.window(&ctx).show(&ctx, |ui| {
                        let heading = FeatureOptions {
                            icon: "fillet",
                            title: "Hole",
                            drag_key: "",
                            moved: egui::Vec2::ZERO,
                            docked: anchor,
                            apply_label: None,
                        };
                        let form = |ui: &mut egui::Ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for row in 0..20 {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(100.0, ROW), egui::Sense::hover());
                                if named == Some(row) && remedy {
                                    note_remedy(ui.ctx(), rect, None);
                                    field.set(rect);
                                } else if named == Some(row) {
                                    let response = ui.interact(rect, egui::Id::unique("named_field"), egui::Sense::click());
                                    note_field_in_use(ui.ctx(), response.id);
                                    field.set(rect);
                                }
                            }
                            ComputeStatus { text: None, busy: false, applying: false }
                        };
                        let notice = |ui: &mut egui::Ui, _new: bool| {
                            if message > 0.0 {
                                ui.allocate_exact_size(egui::vec2(ui.available_width(), message), egui::Sense::hover());
                            }
                        };
                        let keyed = (egui::IdSalt::new("test"), notice);
                        panel.feature_with_notice(ui, heading, (false, true), None, form, keyed, None::<(f32, fn(&mut egui::Ui))>);
                    });
                });
            }
            (registry::rect_of("dialog:body:viewport").unwrap(), field.get(), registry::count_of("dialog:body:scroll_y").unwrap())
        };
        let (form, field, offset) = draw(0.0);
        assert_eq!((form.contains_rect(field), offset), (before, 0.0), "row {named:?} without a message: {field:?} in {form:?}");
        let (form, field, offset) = draw(100.0);
        assert_eq!((form.contains_rect(field), offset > 0.0), (scrolls, scrolls), "row {named:?} with one: {field:?} in {form:?}");
    }
}

/// While a message stands, the field the host names can change: Tab in the box in the view (#39149).
/// The form follows to one the message covers and back round to the first. In a lower window it
/// keeps the field in use above the message. Once the user has scrolled away from that field, it
/// stays where it is.
#[test]
fn a_feature_notice_follows_the_field_typed_elsewhere() {
    const ROW: f32 = 28.0;
    let ctx = crate::test_support::context();
    let time = std::cell::Cell::new(0.0);
    // Where the `named` row is in a window of this height, the form's viewport and its offset, after the
    // wheel moved it by `wheel`.
    let draw = |named: usize, wheel: f32, height: f32| {
        let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, height));
        let field = std::cell::Cell::new(egui::Rect::NOTHING);
        for frame in 0..30 {
            let over = registry::rect_of("dialog:body:viewport").map(|form| form.center());
            registry::clear_handles();
            time.set(time.get() + 0.1);
            let events = match over.filter(|_| frame < 3 && wheel != 0.0) {
                Some(over) => vec![
                    egui::Event::PointerMoved(over),
                    egui::Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, wheel),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    },
                ],
                None => Vec::new(),
            };
            let input = egui::RawInput { screen_rect: Some(vp), time: Some(time.get()), events, ..Default::default() };
            let _ = crate::test_support::raw_frame(&ctx, input, |_| {
                DialogButtons::Bottom.publish(&ctx);
                let side = crate::frame::Side::Right;
                let anchor = egui::pos2(vp.right() - crate::SHELL_GAP, vp.top());
                let panel =
                    Panel::new("Hole", egui::Id::unique("follows"), anchor, vp, side, Panel::feature_frame(&ctx, crate::LayoutMode::Floating, side));
                panel.window(&ctx).show(&ctx, |ui| {
                    let heading =
                        FeatureOptions { icon: "fillet", title: "Hole", drag_key: "", moved: egui::Vec2::ZERO, docked: anchor, apply_label: None };
                    let form = |ui: &mut egui::Ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for row in 0..20 {
                            // As wide as the card, as a dialog's rows are: the scroll area is only as wide as
                            // its content, and beside it the wheel does nothing.
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
                            let response = ui.interact(rect, egui::Id::unique("follows_field").with(row), egui::Sense::click());
                            if row == named {
                                note_field_in_use(ui.ctx(), response.id);
                                field.set(rect);
                            }
                        }
                        ComputeStatus { text: None, busy: false, applying: false }
                    };
                    let notice = |ui: &mut egui::Ui, _new: bool| {
                        ui.allocate_exact_size(egui::vec2(ui.available_width(), 100.0), egui::Sense::hover());
                    };
                    let keyed = (egui::IdSalt::new("test"), notice);
                    panel.feature_with_notice(ui, heading, (false, true), None, form, keyed, None::<(f32, fn(&mut egui::Ui))>);
                });
            });
        }
        (field.get(), registry::rect_of("dialog:body:viewport").unwrap(), registry::count_of("dialog:body:scroll_y").unwrap())
    };
    let (field, form, offset) = draw(0, 0.0, 400.0);
    assert!(form.contains_rect(field) && offset == 0.0, "the first field shows: {field:?} in {form:?}");
    for (row, height) in [(8, 400.0), (0, 400.0), (15, 400.0), (15, 340.0), (15, 400.0), (0, 400.0)] {
        let (field, form, _) = draw(row, 0.0, height);
        assert!(form.contains_rect(field), "row {row} is followed at {height}: {field:?} in {form:?}");
    }
    let (field, form, away) = draw(0, -2000.0, 400.0);
    assert!(field.bottom() < form.top() && away > 0.0, "scrolled away from the first field: {field:?} in {form:?}");
    for height in [400.0, 340.0] {
        let (field, form, offset) = draw(1, 0.0, height);
        assert!(field.bottom() < form.top() && offset == away, "the next one does not bring the form back at {height}: {field:?} in {form:?}");
    }
}
