//! SolidCraft's navigation slots on the kit's navigation bar: its catalogue, icons and commands,
//! and bars measured in its viewport.
use crate::navigation::NavCaps;
use crate::navigation_bar::*;
use crate::navigation_slots::{CATALOGUE, SELECTION_MODE_ICONS, selection_mode_icons};
use crate::ui_kit::nav_bar_layout::measure;
use crate::ui_kit::{NavigationEdge, NavigationKind, NavigationSize};
use egui::{Rect, pos2, vec2};
use serde_json::json;

fn bar_test_context() -> egui::Context {
    // The catalog is process-wide. Install the application's labels before a
    // kit-only fixture can claim it with its smaller set of test messages.
    crate::test_support::host_data();
    crate::ui_kit::test_support::context()
}

#[test]
fn control_view_navigation_runs_a_slot_and_a_menu_choice() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation_bar.slots = ["visual_style", "separator", "pan", "separator", "fit"].map(str::to_owned).into();
    h.settle();
    let describe = |h: &mut crate::scenario::Harness| {
        h.call("ui.describe", json!({}))["result"]["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|module| module["role"] == "view_navigation")
            .unwrap()
            .clone()
    };
    let module = describe(&mut h);
    assert_eq!(module["visible"], true);
    let rows = module["root"]["kind"]["group"]["children"].as_array().unwrap();
    assert_eq!(
        rows.iter().take(5).map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(),
        ["navigation/visual_style", "navigation/separator:1", "navigation/pan", "navigation/separator:2", "navigation/fit"]
    );
    let pan = &rows[2];
    assert_eq!(pan["kind"]["action"]["action"]["command"], json!({"id":"view.tool","params":{"tool":"pan"}}));
    let activate = |h: &mut crate::scenario::Harness, row: &serde_json::Value| {
        let reply = h.call_queued("ui.intent", json!({"instance":module["instance"],"node":row["id"],"act":"activate","phase":"commit"})).0;
        assert_eq!(reply["result"]["results"][0]["outcome"], "handled", "{reply}");
    };
    activate(&mut h, pan);
    assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Pan));
    let styles = rows[0]["kind"]["menu"]["children"].as_array().unwrap();
    let wireframe = styles.iter().find(|row| row["kind"]["action"]["action"]["command"]["params"]["style"] == "wireframe").unwrap();
    activate(&mut h, &rows[0]);
    h.frames(2);
    assert!(crate::scenario::rect_of("nav:style:wireframe").is_some());
    activate(&mut h, wireframe);
    assert_eq!(h.app.ui.visual_style, 2);
    let after = describe(&mut h);
    let slots = &after["root"]["kind"]["group"]["children"];
    assert_eq!(slots[2]["kind"]["action"]["pressed"], true);
    assert_eq!(slots[0]["kind"]["menu"]["icon"], "style_wireframe");
    assert_eq!(
        slots[0]["kind"]["menu"]["children"].as_array().unwrap().iter().find(|row| row["id"] == wireframe["id"]).unwrap()["kind"]["action"]["checked"],
        true
    );
    let rows = slots[0]["kind"]["menu"]["children"].as_array().unwrap();
    let tip = rows.iter().find(|row| row["kind"]["text"]["role"] == "hint").unwrap();
    assert_eq!(
        tip["kind"]["text"]["text"]["msg"],
        json!({
            "id": "navbar.value_tip",
            "args": {
                "name": {"text": h.app.tr_by_id("navbar.visual_style")},
                "value": {"text": h.app.tr_by_id("navbar.style.wireframe")}
            }
        })
    );
    // The row that opens the tangent options shows the chosen one's icon; hidden edges come with
    // visible tangents.
    for (style, icon) in [
        ("shaded_with_edges", "style_visible_tangents"),
        ("shaded_with_faint_tangents", "style_faint_tangents"),
        ("shaded_with_sharp_edges", "style_sharp_edges"),
        ("shaded_with_hidden_edges", "style_visible_tangents"),
    ] {
        h.app.run("view.visual_style", json!({"style":style})).unwrap();
        let module = describe(&mut h);
        let rows = module["root"]["kind"]["group"]["children"][0]["kind"]["menu"]["children"].as_array().unwrap();
        let tangents = &rows.iter().find(|row| row["id"] == "navigation/visual_style/tangent_edges").unwrap()["kind"]["menu"];
        assert_eq!(tangents["icon"], icon, "{style}");
        let options = tangents["children"].as_array().unwrap();
        assert_eq!(
            options.iter().map(|row| row["kind"]["action"]["icon"].as_str().unwrap()).collect::<Vec<_>>(),
            ["style_visible_tangents", "style_faint_tangents", "style_sharp_edges"]
        );
    }
}

#[test]
fn navigation_and_view_menus_toggle_body_styles_without_editing_the_design() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation_bar.slots = vec!["visual_style".into()];
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Box"})).unwrap();
    h.app.run("body.visual_style", json!({"body":"Box","style":"wireframe"})).unwrap();
    h.app.run("view.visual_style", json!({"style":"shaded"})).unwrap();
    h.settle();
    let undo = h.app.session.undo.len();
    assert!(h.app.ui.use_body_styles);
    crate::test_support::click(&mut h, "nav:slot:visual_style");
    h.frames(2);
    crate::test_support::click(&mut h, "nav:style:body_styles");
    assert!(!h.app.ui.use_body_styles);
    assert!(!h.app.prefs().contains("use_body_styles"));
    h.call("ui.start", json!({"command":"view.visual_style"}));
    let rows = crate::context_menu::items(&h.app, &crate::context_menu::Target::VisualStyle);
    assert_eq!(rows.iter().find(|row| row.id == "view.body_styles").unwrap().checked, Some(false));
    h.call("ui.menuPick", json!({"item":"view.body_styles"}));
    assert!(h.app.ui.use_body_styles);
    assert_eq!(h.app.ui.visual_style, 1);
    assert_eq!(h.app.session.doc.body_visual_styles["Box"].name(), "wireframe");
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn control_view_navigation_sets_the_display_checkbox_and_clicks_it_back() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation_bar.slots = vec!["display".into()];
    h.settle();
    let result = h.call("ui.describe", json!({"module":"navigation"}));
    let module = &result["result"]["modules"][0];
    let menu = &module["root"]["kind"]["group"]["children"][0];
    let row = menu["kind"]["menu"]["children"].as_array().unwrap().iter().find(|row| row["id"] == "navigation/display/tool_cursor").unwrap();
    let before = h.app.ui.tool_cursor;
    assert_eq!(row["kind"]["value"]["value"], json!({"bool":before}));
    for _ in 0..2 {
        let intent = json!({"instance":module["instance"], "node":row["id"], "act":{"set":{"bool":!before}}, "phase":"commit"});
        let reply = h.call_queued("ui.intent", intent).0;
        assert_eq!(reply["result"]["results"][0]["outcome"], "handled", "{reply}");
        assert_eq!(h.app.ui.tool_cursor, !before);
    }
    crate::test_support::click(&mut h, "nav:slot:display");
    h.frames(2);
    crate::test_support::click(&mut h, "view:tool_cursor");
    assert_eq!(h.app.ui.tool_cursor, before);
}

/// #42875: the Views button lists the eight standard views, then the design's saved ones as they come and go, and a
/// row that saves the view. A saved view turns the camera to its own place, also one called as a standard view is.
#[test]
fn the_views_button_lists_the_standard_and_the_saved_views() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    assert!(!NavigationBar::default().slots.iter().any(|id| id == "views"), "not on a new bar");
    h.app.preferences.navigation_bar.slots = vec!["views".into()];
    h.settle();
    let rows = |h: &mut crate::scenario::Harness| {
        let described = h.call("ui.describe", json!({"module":"navigation"}))["result"]["modules"][0].clone();
        let menu = &described["root"]["kind"]["group"]["children"][0];
        assert_eq!(menu["id"], "navigation/views");
        let rows = menu["kind"]["menu"]["children"].as_array().unwrap().iter().filter(|row| row["kind"]["action"].is_object());
        rows.map(|row| row["id"].as_str().unwrap().trim_start_matches("navigation/views/").to_owned()).collect::<Vec<_>>()
    };
    let standard = ["top", "front", "right", "left", "back", "bottom", "iso", "home"];
    let saved = crate::modules::view_navigation::saved_view_key;
    assert_eq!(rows(&mut h), [&standard[..], &["save"]].concat());
    let pick = |h: &mut crate::scenario::Harness, row: &str| {
        let instance = h.call("ui.describe", json!({"module":"navigation"}))["result"]["modules"][0]["instance"].clone();
        let intent = json!({"instance":instance, "node":format!("navigation/views/{row}"), "act":"activate", "phase":"commit"});
        let reply = h.call_queued("ui.intent", intent).0;
        assert_eq!(reply["result"]["results"][0]["outcome"], "handled", "{row}: {reply}");
        h.app.cam_anim.take().map_or(h.app.cam, |anim| anim.to)
    };
    for row in &standard[..7] {
        let mut expected = h.app.cam;
        expected.set_view(solidcraft_viewport::StandardView::parse(row).unwrap());
        let to = pick(&mut h, row);
        assert!((to.yaw - expected.yaw).abs() < 1e-9 && (to.pitch - expected.pitch).abs() < 1e-9, "{row}: {to:?}");
    }

    let mut camera = h.app.cam;
    (camera.yaw, camera.pitch) = (0.7, 0.3);
    h.app.run("view.save", json!({"name": "Top", "camera": camera})).unwrap();
    let top = saved("Top");
    assert_eq!(rows(&mut h), [&standard[..], &[top.as_str(), "save"]].concat(), "the menu follows the design");
    let to = pick(&mut h, &top);
    assert!((to.yaw - 0.7).abs() < 1e-9 && (to.pitch - 0.3).abs() < 1e-9, "its own camera: {to:?}");
    pick(&mut h, "save");
    assert_eq!(h.app.session.doc.named_views.len(), 2, "the view on the screen is saved");
    // Saved again it goes to the end of the list, and its row is still its own.
    let other = saved(&h.app.session.doc.named_views[1].name);
    assert_eq!(rows(&mut h), [&standard[..], &[top.as_str(), &other, "save"]].concat());
    camera.yaw = 0.9;
    h.app.run("view.save", json!({"name": "Top", "camera": camera})).unwrap();
    assert_eq!(rows(&mut h), [&standard[..], &[other.as_str(), &top, "save"]].concat());
    let to = pick(&mut h, &top);
    assert!((to.yaw - 0.9).abs() < 1e-9, "the row turned to another view: {to:?}");
    h.app.run("view.delete", json!({"view": "Top"})).unwrap();
    assert_eq!(rows(&mut h), [&standard[..], &[other.as_str(), "save"]].concat());
}

#[test]
fn control_view_navigation_describes_isolate_as_disabled_without_a_selection() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation_bar.slots = vec!["isolate".into()];
    let reply = h.call("ui.describe", json!({"module":"navigation"}));
    let slot = &reply["result"]["modules"][0]["root"]["kind"]["group"]["children"][0];
    assert_eq!(slot["id"], "navigation/isolate");
    assert!(slot["kind"]["action"]["availability"]["disabled"].is_object());
    assert_eq!(slot["kind"]["action"]["pressed"], false);
}

#[test]
fn view_navigation_reuses_idle_placement_and_refreshes_open_menu_choices() {
    let mut h = crate::scenario::Harness::new();
    let initial = h.app.navigation_placement(&h.ctx).unwrap();
    assert!(std::sync::Arc::ptr_eq(&initial, &h.app.navigation_placement(&h.ctx).unwrap()));
    h.app.preferences.scale_bar = !h.app.preferences.scale_bar;
    let updated = h.app.navigation_placement(&h.ctx).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&initial, &updated));
    use crate::ui_kit::present::view_navigation::child;
    let display = child(&updated.root, "display").unwrap();
    let crate::ui_intent::NodeKind::Action(a) = &child(display, "scale_bar").unwrap().kind else { panic!("scale bar action") };
    assert_eq!(a.checked, Some(h.app.preferences.scale_bar));
    h.app.preferences.navigation_bar.slots = vec!["fit".into()];
    let customised = h.app.navigation_placement(&h.ctx).unwrap();
    assert!(child(&customised.root, "display").is_none());
    assert!(child(&customised.root, "fit").is_some());
}

#[test]
fn loading_the_old_stock_bar_adds_selection_once_and_preserves_custom_bars() {
    let mut h = crate::scenario::Harness::new();
    let slots = ["orbit", "pan", "zoom", "separator", "fit", "look_at", "home", "separator", "visual_style", "display"];
    let old = json!({"pick_bodies":true, "preferences":{"navigation_bar":{"slots":slots,"edge":"top"}}});
    h.app.load_prefs(&old.to_string());
    assert_eq!(
        h.app.preferences.navigation_bar.slots,
        ["orbit", "pan", "zoom", "separator", "fit", "look_at", "home", "separator", "selection_mode", "visual_style", "display"]
    );
    assert_eq!(h.app.preferences.navigation_bar.edge, NavigationEdge::Top);
    assert_eq!(h.app.ui.pick_mode, solidcraft_engine::PickMode::Bodies);

    h.app.preferences.navigation_bar.remove(8).unwrap();
    let saved = h.app.prefs();
    h.app.load_prefs(&saved);
    assert_eq!(h.app.preferences.navigation_bar.slots, slots);

    let mut custom = old;
    custom["preferences"]["navigation_bar"]["slots"] = json!(["home", "fit"]);
    h.app.load_prefs(&custom.to_string());
    assert_eq!(h.app.preferences.navigation_bar.slots, ["home", "fit"]);
}

/// The Drag slot shows the robot arm of the choice it holds, and its icons are real masters.
#[test]
fn the_drag_scope_slot_shows_each_choices_icon() {
    use solidcraft_engine::schema::drag_scope::DragScope;
    crate::navigation_slots::install();
    let slot = find(crate::navigation_slots::DRAG_SCOPE).unwrap();
    for scope in DragScope::ALL {
        let icon = crate::drag_scope::bar_icon(scope);
        let resolved = crate::icon_svg::resolve(icon);
        assert!(!resolved.placeholder, "{scope:?}: {icon}");
        let ui = crate::UiState { drag_scope: scope, ..Default::default() };
        assert_eq!(slot.current_icon(crate::navigation_slots::value(&ui, slot)), icon);
    }
    assert!(slot.available(false, true) && !slot.available(true, false), "where a click picks from the model, flat canvases too");
    let caps = crate::navigation::NavCaps::MODEL;
    assert!(
        crate::modules::view_navigation::shows(slot, caps, false) && !crate::modules::view_navigation::shows(slot, caps, true),
        "not in a sketch or Render"
    );
}

#[test]
fn selection_mode_icons_resolve_to_real_masters() {
    crate::navigation_slots::install();
    assert_eq!(SELECTION_MODE_ICONS.len(), 6);
    for (mode, icon) in selection_mode_icons() {
        let resolved = crate::icon_svg::resolve(icon);
        assert!(!resolved.placeholder, "{mode:?}: {icon}");
        assert_eq!(resolved.master, icon);
    }
}

#[test]
fn the_selection_mode_slot_shows_each_modes_icon_and_name() {
    crate::navigation_slots::install();
    let slot = find("selection_mode").unwrap();
    assert_eq!(selection_mode_icons().map(|(mode, _)| mode).collect::<Vec<_>>(), solidcraft_engine::PickMode::ALL);
    for (mode, icon) in selection_mode_icons() {
        let ui = crate::UiState { pick_mode: mode, ..Default::default() };
        assert_eq!(slot.current_icon(crate::navigation_slots::value(&ui, slot)), icon);
    }
    // The menus whose icon shows the setting they hold offer "Shows: Icon and value / Icon only".
    let holds_value = |id| !find(id).unwrap().value_icons.is_empty();
    assert!(holds_value("selection_mode") && holds_value("visual_style") && !holds_value("display"));
    // The selection menu is a small icon like the bar's other buttons; its tooltip names the mode.
    assert_eq!(NavigationBar::default().menu_display("selection_mode"), MenuDisplay::IconOnly);
}

#[test]
fn slot_icons_follow_current_style_and_display_toggle_meanings() {
    crate::navigation_slots::install();
    let slot = find("visual_style").unwrap();
    for (style, icon) in [
        (0, "style_shaded_edges"),
        (1, "style_shaded"),
        (2, "style_wireframe"),
        (3, "style_hidden_edges"),
        (4, "style_sharp_edges"),
        (5, "style_faint_tangents"),
    ] {
        assert_eq!(slot.current_icon(style), icon);
        let resolved = crate::icon_svg::resolve(icon);
        assert!(!resolved.placeholder, "{style}: {icon}");
        assert_eq!(resolved.master, if style == 0 { "style" } else { icon });
    }
    assert_eq!(slot.current_icon(u8::MAX), "style_shaded_edges");
    for icon in ["style_translucent", "style_visible_tangents"] {
        assert!(!crate::icon_svg::resolve(icon).placeholder, "{icon}");
    }
    for id in ["display", "grid", "ground_shadow", "ambient_occlusion"] {
        assert_eq!(find(id).unwrap().current_icon(2), id);
    }
}

#[test]
fn slot_catalogue_uses_registered_commands_and_existing_icons() {
    crate::navigation_slots::install();
    let mut ids = std::collections::BTreeSet::new();
    for slot in CATALOGUE {
        assert!(ids.insert(slot.id), "duplicate catalogue id {}", slot.id);
        match slot.command {
            Some(command) => assert!(solidcraft_engine_app::find_command(command).is_some(), "{}", slot.id),
            None => assert!(["projection", "display", "sheet_zoom", "separator", "isolate", "line_width"].contains(&slot.id)),
        }
        if slot.kind != NavigationKind::Separator {
            assert!(!crate::icon_svg::resolve(slot.icon).placeholder, "{}: {}", slot.id, slot.icon);
        }
    }
}

#[test]
fn measured_bar_drops_labels_then_overflows_in_order_without_compass_overlap() {
    crate::navigation_slots::install();
    let prefs = NavigationBar { labels: Labels::Labels, ..Default::default() };
    for width in [5.0, 39.0, 46.0, 90.0, 160.0, 250.0, 310.0, 700.0, 1400.0] {
        for height in [30.0, 80.0, 130.0, 240.0, 720.0] {
            let canvas = Rect::from_min_size(pos2(20.0, 30.0), vec2(width, height));
            let bar = measure(canvas, &prefs, |slot| NavCaps::MODEL.shows(slot), |_| 50.0);
            let layout = crate::viewport_layout::Layout::with_content(
                canvas,
                canvas,
                &[],
                1.0,
                crate::prefs::NavigatorStyle::Custom,
                egui::Vec2::ZERO,
                bar.rect,
            );
            assert!(!layout.axis_view.intersect(bar.rect).is_positive());
            if !bar.rect.is_positive() {
                continue;
            }
            assert!(canvas.contains_rect(bar.rect));
            assert_eq!(bar.rect.height(), crate::ui_kit::NavigationMetrics::for_size(prefs.size).height());
            let mut previous = bar.rect.left();
            for (_, rect) in &bar.slots {
                assert!(bar.rect.contains_rect(*rect));
                assert!(rect.left() >= previous);
                previous = rect.right();
            }
            if bar.more.is_positive() {
                assert!(!bar.labels);
                assert!(bar.rect.contains_rect(bar.more));
                assert!(bar.more.left() >= previous);
            }
            let order: Vec<_> = bar.slots.iter().map(|(slot, _)| slot.id).chain(bar.overflow.iter().map(|slot| slot.id)).collect();
            assert_eq!(order, prefs.slots);
        }
    }
    let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 720.0));
    assert!(measure(wide, &prefs, |slot| NavCaps::MODEL.shows(slot), |_| 50.0).labels);
    // The default row without labels or menu values is 382 wide, with 12 at each edge: 406.
    let middle = Rect::from_min_size(pos2(0.0, 0.0), vec2(430.0, 720.0));
    let bar = measure(middle, &prefs, |slot| NavCaps::MODEL.shows(slot), |_| 50.0);
    assert!(!bar.labels && bar.overflow.is_empty(), "text disappears before slots fold");
}

/// #8120: in a narrow view the slots before Isolate fold into More and Isolate stays on the bar;
/// with no room even for it, it folds like the rest.
#[test]
fn a_narrow_bar_folds_other_slots_before_isolate() {
    crate::navigation_slots::install();
    let mut prefs = NavigationBar::default();
    prefs.slots.push("isolate".into());
    let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(250.0, 720.0));
    let bar = measure(narrow, &prefs, |_| true, |_| 50.0);
    assert!(!bar.overflow.is_empty(), "the view is too narrow for every slot");
    assert_eq!(bar.slots.last().map(|(slot, _)| slot.id), Some("isolate"), "Isolate stays, last on the row");
    assert!(!bar.overflow.iter().any(|slot| slot.id == "isolate"));
    assert!(narrow.contains_rect(bar.rect));
    let order: Vec<_> =
        bar.slots.iter().map(|(slot, _)| slot.id).filter(|id| *id != "isolate").chain(bar.overflow.iter().map(|slot| slot.id)).collect();
    assert_eq!(order, NavigationBar::default().slots, "the others keep their order across the row and More");
    let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(90.0, 720.0));
    let bar = measure(tiny, &prefs, |_| true, |_| 50.0);
    assert!(bar.slots.is_empty() && bar.overflow.last().is_some_and(|slot| slot.id == "isolate"), "no room: everything folds");
}

#[test]
fn measured_bar_honours_size_position_and_ignores_unknown_slots() {
    crate::navigation_slots::install();
    let canvas = Rect::from_min_size(pos2(20.0, 30.0), vec2(700.0, 500.0));
    for size in [NavigationSize::Compact, NavigationSize::Regular] {
        for position in [Position::Centre, Position::Left, Position::Right] {
            let prefs: NavigationBar = serde_json::from_value(json!({"slots":["future", "pan", "fit"], "size":size, "position":position})).unwrap();
            let bar = measure(canvas, &prefs, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
            assert_eq!(bar.slots.iter().map(|(slot, _)| slot.id).collect::<Vec<_>>(), ["pan", "fit"]);
            assert!(bar.slots.iter().all(|(_, rect)| rect.height() == size.points()));
            match position {
                Position::Centre => assert_eq!(bar.rect.center().x, canvas.center().x),
                Position::Left => assert_eq!(bar.rect.left(), canvas.left() + crate::ui_kit::NAV_EDGE),
                Position::Right => assert_eq!(bar.rect.right(), canvas.right() - crate::ui_kit::NAV_EDGE),
            }
        }
    }
}

#[test]
fn a_bar_on_the_top_edge_sits_under_the_top_and_keeps_the_corner_controls_below_it() {
    crate::navigation_slots::install();
    use crate::ui_kit::NAV_BOTTOM;
    // Older settings have no edge and keep the bar at the bottom; a bad value recovers the same way.
    let old: NavigationBar = serde_json::from_value(json!({"position": "right"})).unwrap();
    assert_eq!(old.edge, NavigationEdge::Bottom);
    let bad: NavigationBar = serde_json::from_value(json!({"edge": "sideways"})).unwrap();
    assert_eq!(bad.edge, NavigationEdge::Bottom);
    assert!(validate(&json!({"edge": "sideways"})).is_err());
    assert!(validate(&json!({"edge": "top"})).is_ok());
    let canvas = Rect::from_min_size(pos2(20.0, 30.0), vec2(900.0, 600.0));
    for position in [Position::Centre, Position::Left, Position::Right] {
        for edge in [NavigationEdge::Bottom, NavigationEdge::Top] {
            let prefs: NavigationBar = serde_json::from_value(json!({"position": position, "edge": edge})).unwrap();
            assert_eq!(serde_json::to_value(&prefs).unwrap()["edge"], if edge == NavigationEdge::Top { "top" } else { "bottom" });
            let bar = measure(canvas, &prefs, |slot| NavCaps::MODEL.shows(slot), |_| 50.0);
            match edge {
                NavigationEdge::Bottom => assert_eq!(bar.rect.bottom(), canvas.bottom() - NAV_BOTTOM),
                NavigationEdge::Top => assert_eq!(bar.rect.top(), canvas.top() + NAV_BOTTOM),
            }
            for corner in [egui::Vec2::ZERO, vec2(120.0, 32.0)] {
                let layout =
                    crate::viewport_layout::Layout::with_content(canvas, canvas, &[], 1.0, crate::prefs::NavigatorStyle::Custom, corner, bar.rect);
                // The axis view keeps its full size: on top, it moves down past the bar instead.
                assert_eq!(
                    layout.axis_view.width(),
                    crate::viewport::axis_view_size(crate::prefs::NavigatorStyle::Custom, crate::prefs::NavigatorSize::Normal)
                );
                assert!(!layout.axis_view.intersect(bar.rect).is_positive(), "{position:?} {edge:?}");
                assert!(!layout.confirm.intersect(bar.rect).is_positive(), "{position:?} {edge:?}");
                assert!(!layout.confirm.intersect(layout.axis_view).is_positive(), "{position:?} {edge:?}");
            }
        }
    }
}

#[test]
fn navigation_slot_visuals_never_use_focus_as_a_fill() {
    crate::navigation_slots::install();
    use crate::ui_kit::{NavigationFill, navigation_visual};
    for kind in [NavigationKind::Action, NavigationKind::Tool, NavigationKind::Toggle, NavigationKind::Menu] {
        for keyboard_focus in [false, true] {
            assert_eq!(
                navigation_visual(kind, false, false, false, keyboard_focus),
                (NavigationFill::None, keyboard_focus),
                "{kind:?}: idle or released"
            );
            for (hovered, pressed) in [(true, false), (false, true), (true, true)] {
                assert_eq!(
                    navigation_visual(kind, false, hovered, pressed, keyboard_focus),
                    (if pressed { NavigationFill::Press } else { NavigationFill::Hover }, keyboard_focus),
                    "{kind:?}: hover or press"
                );
            }
            let active_fill = match kind {
                NavigationKind::Action => NavigationFill::None,
                NavigationKind::Menu => NavigationFill::Press,
                _ => NavigationFill::Active,
            };
            assert_eq!(
                navigation_visual(kind, true, false, false, keyboard_focus),
                (active_fill, keyboard_focus),
                "{kind:?}: active tool/toggle or open menu"
            );
        }
    }
}

#[test]
fn navigation_slot_pointer_clicks_release_focus_and_leave_no_fill() {
    crate::navigation_slots::install();
    use crate::ui_kit::{NavigationButton, navigation_button};
    use egui::{Color32, Event, RawInput, Shape};
    use solidcraft_theme::Tokens;

    fn fill(output: &egui::FullOutput, bounds: Rect) -> Option<Color32> {
        let mut fill = None;
        for shape in &output.shapes {
            crate::ui_kit::test_support::each_shape(&shape.shape, &mut |shape| {
                if let Shape::Rect(rect) = shape
                    && rect.rect == bounds
                    && rect.fill != Color32::TRANSPARENT
                {
                    fill = Some(rect.fill);
                }
            });
        }
        fill
    }

    for kind in [NavigationKind::Action, NavigationKind::Tool, NavigationKind::Toggle] {
        let ctx = bar_test_context();
        let bounds = Rect::from_min_size(pos2(20.0, 30.0), vec2(26.0, 26.0));
        let draw = |events, selected| {
            let mut focused = false;
            let mut clicked = false;
            let output = crate::ui_kit::test_support::raw_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 400.0))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    let response = navigation_button(
                        ui,
                        bounds,
                        NavigationButton { id: "regression", label: "Fit", icon: "fit", selected, kind, labels: false, menu: false },
                    );
                    focused = response.has_focus();
                    clicked = response.clicked();
                },
            );
            (output, focused, clicked)
        };
        draw(vec![], false);
        draw(vec![Event::PointerMoved(bounds.center())], false);
        let pressed = draw(crate::ui_kit::test_support::pointer(bounds.center(), true), false);
        assert_eq!(fill(&pressed.0, bounds), Some(Tokens::get().nav_press), "{kind:?}: pressed");
        let released = draw(crate::ui_kit::test_support::pointer(bounds.center(), false), false);
        assert!(released.2, "{kind:?}: real pointer activation");
        assert!(!released.1, "{kind:?}: pointer activation must surrender focus");
        let away = draw(vec![Event::PointerMoved(pos2(200.0, 200.0))], false);
        assert_eq!(fill(&away.0, bounds), None, "{kind:?}: no lingering fill");
        if kind != NavigationKind::Action {
            let active = draw(vec![], true);
            assert_eq!(fill(&active.0, bounds), Some(Tokens::get().selected_bg));
            draw(crate::ui_kit::test_support::pointer(bounds.center(), true), true);
            let released = draw(crate::ui_kit::test_support::pointer(bounds.center(), false), true);
            assert!(released.2 && !released.1);
            let off = draw(vec![Event::PointerMoved(pos2(200.0, 200.0))], false);
            assert_eq!(fill(&off.0, bounds), None, "{kind:?}: tool/toggle released");
        }
    }
}

#[test]
fn navigation_list_operations_check_indices_caps_duplicates_and_separators() {
    crate::navigation_slots::install();
    let mut bar = NavigationBar { slots: Vec::new(), ..Default::default() };
    assert!(bar.insert(1, "pan").is_err());
    assert!(bar.insert(0, "unknown").is_err());
    bar.insert(0, "pan").unwrap();
    bar.insert(0, "fit").unwrap();
    bar.insert(2, "home").unwrap();
    assert_eq!(bar.slots, ["fit", "pan", "home"]);
    assert!(bar.insert(0, "pan").is_err());
    assert_eq!(bar.move_to(0, 3).unwrap(), 2);
    assert_eq!(bar.slots, ["pan", "home", "fit"]);
    assert_eq!(bar.move_to(2, 0).unwrap(), 0);
    assert_eq!(bar.move_to(0, 1).unwrap(), 0);
    let before = bar.clone();
    for (from, gap) in [(usize::MAX, 0), (0, usize::MAX), (3, 0)] {
        assert!(bar.move_to(from, gap).is_err());
        assert_eq!(bar, before);
    }
    assert!(bar.remove(usize::MAX).is_err());
    bar.remove(1).unwrap();
    assert_eq!(bar.slots, ["fit", "home"]);
    for _ in 0..MAX_SEPARATORS {
        bar.insert(0, "separator").unwrap();
    }
    assert!(bar.insert(0, "separator").is_err());
    for slot in CATALOGUE {
        if bar.slots.len() == MAX_SLOTS {
            break;
        }
        if slot.id != "separator" && !bar.slots.iter().any(|id| id == slot.id) {
            bar.insert(bar.slots.len(), slot.id).unwrap();
        }
    }
    assert_eq!(bar.slots.len(), MAX_SLOTS);
    assert_eq!(bar.can_insert("pan"), Err("navbar.custom.full"));
    assert!(bar.insert(0, "pan").is_err());
    while !bar.slots.is_empty() {
        bar.remove(0).unwrap();
    }
    assert!(bar.remove(0).is_err());
    assert!(bar.move_to(0, 0).is_err());
}

#[test]
fn navigation_menu_options_round_trip_and_old_lists_load() {
    crate::navigation_slots::install();
    let old: NavigationBar = serde_json::from_value(json!({"slots":["visual_style","display","future"]})).unwrap();
    assert_eq!(old.slots, ["visual_style", "display", "future"]);
    assert_eq!(old.menu_display("visual_style"), MenuDisplay::IconOnly);
    assert_eq!(old.menu_display("selection_mode"), MenuDisplay::IconOnly);
    assert_eq!(old.menu_display("render_mode"), MenuDisplay::IconAndValue);
    let value = json!({"slots":["visual_style","display"], "slot_options":{"visual_style":{"shows":"icon_and_value"}}});
    validate(&value).unwrap();
    let bar: NavigationBar = serde_json::from_value(value).unwrap();
    assert_eq!(bar.menu_display("visual_style"), MenuDisplay::IconAndValue);
    assert_eq!(serde_json::from_value::<NavigationBar>(serde_json::to_value(&bar).unwrap()).unwrap(), bar);
    for bad in [json!(null), json!([]), json!(true), json!({"shows":"future"}), json!({"shows":[]} )] {
        let bar: NavigationBar = serde_json::from_value(json!({"slot_options":{"visual_style":bad}})).unwrap();
        assert_eq!(bar.menu_display("visual_style"), MenuDisplay::IconOnly);
    }
    assert!(validate(&json!({"slot_options":[]})).is_err());
    assert!(validate(&json!({"slot_options":{"visual_style":{"shows":"future"}}})).is_err());
    assert!(validate(&json!({"slot_options":{"visual_style":{"hostile":1}}})).is_err());
}

#[test]
fn navigation_drop_index_handles_edges_empty_and_hostile_coordinates() {
    crate::navigation_slots::install();
    use crate::ui_kit::drop_index;
    for (x, gap) in [(-100.0, 0), (9.0, 0), (10.0, 1), (29.0, 1), (30.0, 2), (100.0, 2), (f32::NAN, 2), (f32::INFINITY, 2)] {
        assert_eq!(drop_index(x, [10.0, 30.0]), gap);
    }
    assert_eq!(drop_index(0.0, []), 0);
}

#[test]
fn navigation_menu_value_width_is_independent_of_global_button_labels() {
    crate::navigation_slots::install();
    let mut bar = NavigationBar { slots: vec!["visual_style".into(), "display".into()], ..Default::default() };
    let content = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0));
    let before = measure(content, &bar, |slot| NavCaps::MODEL.shows(slot), |_| 100.0);
    bar.slot_options.insert("visual_style".into(), SlotOptions { shows: MenuDisplay::IconAndValue });
    let value = measure(content, &bar, |slot| NavCaps::MODEL.shows(slot), |_| 100.0);
    assert_eq!(value.slots[0].1.width(), before.slots[0].1.width() + 100.0 + crate::ui_kit::NAV_MENU_GAP);
    assert_eq!(value.slots[1].1.width(), before.slots[1].1.width());
    bar.labels = Labels::Labels;
    let labels = measure(content, &bar, |slot| NavCaps::MODEL.shows(slot), |_| 100.0);
    assert_eq!(labels.slots.iter().map(|(_, rect)| *rect).collect::<Vec<_>>(), value.slots.iter().map(|(_, rect)| *rect).collect::<Vec<_>>());
}

#[test]
fn navigation_drop_adds_moves_removes_and_rejects_stale_sources() {
    crate::navigation_slots::install();
    let mut bar = NavigationBar { slots: vec!["separator".into(), "pan".into(), "separator".into()], ..Default::default() };
    let original = bar.slots.clone();
    assert_eq!(bar.drop_slot(&original, Some(2), "separator", Some(0)).unwrap(), Some(0));
    assert_eq!(bar.slots, ["separator", "separator", "pan"]);
    let before = bar.clone();
    assert!(bar.drop_slot(&original, Some(1), "pan", None).is_err());
    assert_eq!(bar, before);
    assert!(bar.drop_slot(&bar.slots.clone(), Some(0), "pan", None).is_err());
    let original = bar.slots.clone();
    assert_eq!(bar.drop_slot(&original, None, "fit", Some(3)).unwrap(), Some(3));
    let original = bar.slots.clone();
    assert_eq!(bar.drop_slot(&original, Some(3), "fit", None).unwrap(), None);
    assert_eq!(bar, before);
    assert_eq!(bar.drop_slot(&bar.slots.clone(), None, "fit", None).unwrap(), None);
}

#[test]
fn navigation_board_metrics_and_state_colors_are_shared_in_both_themes() {
    crate::navigation_slots::install();
    use crate::ui_kit::*;
    assert_eq!(NavigationSize::default(), NavigationSize::Regular);
    for (size, button, icon, height, radius, button_radius) in
        [(NavigationSize::Regular, 32.0, 18.0, 40.0, 10, 7), (NavigationSize::Compact, 26.0, 16.0, 34.0, 9, 6)]
    {
        let metrics = NavigationMetrics::for_size(size);
        assert_eq!(
            (metrics.button, metrics.icon, metrics.height(), metrics.radius, metrics.button_radius),
            (button, icon, height, radius, button_radius)
        );
    }
    assert_eq!((NAV_BORDER, NAV_PADDING, NAV_GAP, NAV_BOTTOM, NAV_EDGE), (1.0, 3.0, 2.0, 7.0, 12.0));
    assert_eq!((NAV_SEPARATOR, NAV_SEPARATOR_HEIGHT, NAV_MENU_LEFT, NAV_MENU_RIGHT, NAV_MENU_GAP, NAV_CHEVRON), (9.0, 18.0, 7.0, 6.0, 5.0, 12.0));
    assert_eq!((NAV_STAGE_HEIGHT, NAV_STAGE_INSET, NAV_TILE_HEIGHT, NAV_TILE_ADD), (96.0, 12.0, 32.0, 22.0));
    assert_eq!(
        (NAV_MARKER_HEIGHT, NAV_GHOST_OPACITY, NAV_TILE_DRAG_OPACITY, NAV_IDLE_OPACITY, NAV_FADE_SECONDS, NAV_TOOLTIP_DELAY),
        (24.0, 0.7, 0.55, 0.45, 0.12, 0.8)
    );
    for tokens in [solidcraft_theme::Tokens::light(), solidcraft_theme::Tokens::dark()] {
        let _theme = solidcraft_theme::scoped_tokens(tokens);
        assert_eq!(navigation_fill(&tokens, NavigationFill::None), None);
        assert_eq!(navigation_fill(&tokens, NavigationFill::Hover), Some(tokens.nav_hover));
        assert_eq!(navigation_fill(&tokens, NavigationFill::Press), Some(tokens.nav_press));
        assert_eq!(navigation_fill(&tokens, NavigationFill::Active), Some(tokens.selected_bg));
        assert_eq!(navigation_fill(&tokens, NavigationFill::Strong), Some(tokens.form_primary_fill));
        assert_eq!(navigation_ink(&tokens, NavigationFill::Strong), tokens.on_accent);
        let frame = navigation_popup_frame();
        assert_eq!(frame.fill, tokens.dialog_body);
        assert_eq!(frame.stroke, Menu::frame().stroke);
        assert_eq!(frame.corner_radius, Menu::frame().corner_radius);
        assert_eq!(frame.inner_margin, Menu::frame().inner_margin);
        assert_eq!(frame.shadow, Container::menu_frame().shadow, "navigation inherits the shared popup elevation");
    }
    assert_eq!((NAV_POPUP_WIDTH, NAV_CONTEXT_WIDTH, NAV_MORE_WIDTH, NAV_POPUP_GAP), (244.0, 232.0, 200.0, 6.0));
    for (idle, opacity) in [(NavigationIdle::Always, 1.0), (NavigationIdle::Fade, 0.45), (NavigationIdle::Hide, 0.0)] {
        assert_eq!(navigation_opacity(idle, false), opacity);
        assert_eq!(navigation_opacity(idle, true), 1.0);
    }
}

#[test]
fn navigation_board_popup_width_includes_its_border_and_padding() {
    crate::navigation_slots::install();
    use crate::ui_kit::*;
    let ctx = bar_test_context();
    for tokens in [solidcraft_theme::Tokens::light(), solidcraft_theme::Tokens::dark()] {
        let _theme = solidcraft_theme::scoped_tokens(tokens);
        for width in [NAV_POPUP_WIDTH, NAV_CONTEXT_WIDTH, NAV_MORE_WIDTH] {
            let bounds = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(width, 300.0));
            let mut outer = Rect::NOTHING;
            let mut row = Rect::NOTHING;
            for _ in 0..3 {
                crate::ui_kit::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
                    let output = Menu::popup_with_bounds(
                        ui.ctx(),
                        egui::Id::unique(("navigation_width_fixture", width.to_bits())),
                        MenuAnchor::Point(bounds.min),
                        &[Item::action("fit", "Fit", "fit")],
                        false,
                        bounds,
                    );
                    outer = output.rect.unwrap();
                    row = output.rows[0].1.rect;
                });
            }
            assert!(bounds.contains_rect(outer), "actual popup stays within its navigation capacity");
            assert_eq!(row.height(), tokens.control_height + tokens.space_2);
            assert_eq!(row.left() - outer.left(), f32::from(Menu::frame().inner_margin.left) + Menu::frame().stroke.width);
            assert_eq!(outer.right() - row.right(), f32::from(Menu::frame().inner_margin.right) + Menu::frame().stroke.width);
        }
    }
}

/// A label longer than its menu row (the Display menu's "Perspective while orbiting, ortho on
/// faces", #8700) is cut with an ellipsis before the row's check, not drawn past the menu's edge;
/// a short one is drawn whole.
#[test]
fn a_long_menu_row_label_ends_in_an_ellipsis_inside_its_row() {
    crate::navigation_slots::install();
    use crate::ui_kit::*;
    for (label, selected, cut) in [
        ("Perspective while orbiting, ortho on faces", false, true),
        ("Perspective while orbiting, ortho on faces", true, true),
        ("Show tool at cursor", true, false),
    ] {
        let ctx = bar_test_context();
        let mut row = Rect::NOTHING;
        let mut output = None;
        for _ in 0..2 {
            output = Some(crate::ui_kit::test_support::raw_frame(
                &ctx,
                egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 240.0))), ..Default::default() },
                |ui| {
                    Menu::show(ui, NAV_POPUP_WIDTH, |ui| {
                        // Exercise the runtime definition adapter with literal captions, independent
                        // of the active locale or synthetic command identity.
                        let _labels = solidcraft_ui_text::resolved_labels();
                        let mut item = Item::action("row", label, "select");
                        item.checked = selected.then_some(true);
                        row = MenuItem::from_item(&item, false).show(ui).rect;
                    });
                },
            ));
        }
        let output = output.unwrap();
        let text = crate::ui_kit::test_support::text_shapes(&output).find(|t| t.galley.text() == label).unwrap_or_else(|| panic!("{label} is drawn"));
        assert_eq!(text.galley.elided, cut, "{label}");
        let end = row.right() - NAV_MENU_INSET - if selected { solidcraft_theme::Tokens::get().space_14 } else { 0.0 };
        let drawn = text.pos.x + text.galley.size().x;
        assert!(drawn <= end, "{label}: ends at {drawn}, past {end}");
    }
}

#[test]
fn navigation_board_position_aliases_migrate_and_editor_alignment_follows_position() {
    crate::navigation_slots::install();
    use crate::ui_kit::nav_bar_layout::editor_layout;
    use crate::ui_kit::*;
    let stage = Rect::from_min_size(pos2(100.0, 200.0), vec2(640.0, NAV_STAGE_HEIGHT));
    for (legacy, current, position) in
        [("bottom", "centre", Position::Centre), ("bottom_left", "left", Position::Left), ("bottom_right", "right", Position::Right)]
    {
        let bar: NavigationBar = serde_json::from_value(json!({"position":legacy,"slots":["orbit","pan","fit","look_at","visual_style"]})).unwrap();
        assert_eq!(bar.position, position);
        assert_eq!(serde_json::to_value(&bar).unwrap()["position"], current);
        for size in [NavigationSize::Compact, NavigationSize::Regular] {
            let bar = NavigationBar { size, ..bar.clone() };
            let preview = editor_layout(stage, &bar, |_| 0.0);
            let live = measure(stage, &bar, |slot| NavCaps::MODEL.shows(slot), |_| 0.0);
            assert_eq!(preview.rect.bottom(), stage.bottom() - NAV_BORDER - NAV_STAGE_INSET);
            let top = editor_layout(stage, &NavigationBar { edge: NavigationEdge::Top, ..bar.clone() }, |_| 0.0);
            assert_eq!(top.rect.top(), stage.top() + NAV_BORDER + NAV_STAGE_INSET);
            assert_eq!(preview.rect.height(), NavigationMetrics::for_size(size).height());
            match position {
                Position::Centre => assert_eq!(preview.rect.center().x, stage.center().x),
                Position::Left => assert_eq!(preview.rect.left(), stage.left() + NAV_BORDER + NAV_STAGE_INSET),
                Position::Right => assert_eq!(preview.rect.right(), stage.right() - NAV_BORDER - NAV_STAGE_INSET),
            }
            assert_eq!(preview.slots.iter().map(|(slot, _)| slot.id).collect::<Vec<_>>(), bar.slots);
            for ((slot, rect), (live_slot, live_rect)) in preview.slots.iter().zip(&live.slots) {
                assert_eq!(slot.id, live_slot.id);
                assert_eq!(rect.width(), live_rect.width() + if slot.kind == NavigationKind::Menu { 2.0 * NAV_BORDER } else { 0.0 });
            }
        }
    }
}

#[test]
fn navigation_board_drops_menu_value_text_before_folding_slots() {
    crate::navigation_slots::install();
    let mut bar = NavigationBar { slots: vec!["pan".into(), "visual_style".into(), "display".into()], ..Default::default() };
    bar.slot_options.insert("visual_style".into(), SlotOptions { shows: MenuDisplay::IconAndValue });
    let wide = measure(Rect::from_min_size(egui::Pos2::ZERO, vec2(700.0, 200.0)), &bar, |slot| NavCaps::MODEL.shows(slot), |_| 120.0);
    assert!(wide.values && wide.overflow.is_empty());
    let narrow = measure(Rect::from_min_size(egui::Pos2::ZERO, vec2(220.0, 200.0)), &bar, |slot| NavCaps::MODEL.shows(slot), |_| 120.0);
    assert!(!narrow.values && narrow.overflow.is_empty());
    let folded = measure(Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 200.0)), &bar, |slot| NavCaps::MODEL.shows(slot), |_| 120.0);
    assert!(!folded.values && !folded.overflow.is_empty());
    assert_eq!(folded.more.size(), vec2(32.0, 32.0));
}
