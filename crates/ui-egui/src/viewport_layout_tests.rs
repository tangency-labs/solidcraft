use super::*;
use crate::scenario::Harness;
use crate::viewport::NavMode;
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_viewport::StandardView;

/// SolidCraft's default navigation bar measured on `canvas` with `caps`.
fn default_bar(canvas: Rect, caps: crate::navigation::NavCaps) -> Rect {
    crate::navigation_slots::install();
    crate::ui_kit::nav_bar_layout::measure(canvas, &Default::default(), |slot| caps.shows(slot), |_| 0.0).rect
}

fn bar_rect(canvas: Rect) -> Rect {
    default_bar(canvas, crate::navigation::NavCaps::MODEL)
}

fn assert_navigator_shared_zoom(app: &crate::SolveApp, camera: Camera) {
    let context = format!(
        "host={}, measured={}, render={}, fov={}, up={:?}, viewport={:?}, shell_content={:?}",
        app.universal_panel_host_enabled(),
        app.universal_panel_frame().is_some(),
        crate::render_workspace::active(app),
        camera.fov,
        camera.up,
        app.viewport.rect,
        app.shell.content,
    );
    if crate::render_workspace::active(app) && app.universal_panel_frame().is_some() {
        let layout = app.viewport.layout.as_ref().expect(&context);
        let usable = crate::shell::host_usable(app).expect(&context);
        let picture = crate::render_workspace::host_picture_layout(app, layout, &usable).expect(&context);
        let region = picture.usable.as_ref().expect(&context);
        assert!(
            region
                .fit_rect_with_clearance(
                    1.0,
                    solidcraft_engine::panels::Point { x: picture.viewport.center().x, y: picture.viewport.center().y },
                    solidcraft_theme::Tokens::get().space_8,
                )
                .is_some(),
            "the Render fixture must leave clear picture room: {context}; free={:?}",
            region.free
        );
    }
    let bounds = Aabb3 { min: Vec3::new(120.0, -35.0, 5.0), max: Vec3::new(180.0, -5.0, 15.0) };
    let centre = bounds.center();
    let radius = bounds.diagonal() * 0.5;
    let offset = Vec3::new(radius, radius, radius);
    let sphere = Aabb3 { min: centre - offset, max: centre + offset };
    let mut front = camera;
    front.set_view(StandardView::Front);
    let distance = app.try_fitted_bounds(front, &sphere).expect(&context).distance;
    let reference = app.navigator_fitted_bounds(front, &bounds).expect(&context);
    let mut directions = Vec::new();
    for view in
        [StandardView::Front, StandardView::Back, StandardView::Left, StandardView::Right, StandardView::Top, StandardView::Bottom, StandardView::Iso]
    {
        let mut requested = camera;
        requested.set_view(view);
        directions.push(requested);
    }
    for yaw in [-3.0, -1.0, 1.0, 3.0] {
        for pitch in [-1.0, 1.0] {
            directions.push(Camera {
                yaw: yaw * std::f64::consts::FRAC_PI_4,
                pitch: pitch * (1.0_f64 / 3.0_f64.sqrt()).det_asin(),
                roll: 0.17,
                ..camera
            });
        }
    }
    for requested in directions {
        let fitted = app.navigator_fitted_bounds(requested, &bounds).expect(&context);
        assert_eq!(fitted.distance.to_bits(), distance.to_bits(), "every navigator direction uses the Front probe's zoom");
        assert_eq!(
            (fitted.yaw, fitted.pitch, fitted.roll, fitted.up, fitted.fov),
            (requested.yaw, requested.pitch, requested.roll, requested.up, requested.fov)
        );
        if app.universal_panel_frame().is_some() {
            let layout = app.viewport.layout.as_ref().unwrap();
            let usable = crate::shell::host_usable(app).unwrap();
            let (projection, fov) = if crate::render_workspace::active(app) {
                (crate::render_workspace::host_picture_layout(app, layout, &usable).unwrap(), requested.fov)
            } else {
                (host_projection_layout(layout, &usable, layout.viewport).unwrap(), app.view_fov())
            };
            assert!((fitted.target - centre).dot(fitted.back()).abs() < 1e-8, "the contour offset must stay in the image plane");
            let viewport = projection.viewport;
            let project = |camera| {
                let effective = Camera { fov, ..camera };
                let (x, y, _) = effective.to_screen(centre, f64::from(viewport.width()), f64::from(viewport.height()), distance * 4.0).unwrap();
                pos2(viewport.left() + x as f32, viewport.top() + y as f32)
            };
            let focus = project(fitted);
            let reference_focus = project(reference);
            assert!((focus - reference_focus).length() < 1e-3, "every navigator direction keeps one screen centre: {focus:?} vs {reference_focus:?}");
            assert!(
                projection.usable.as_ref().unwrap().free.iter().any(|piece| crate::panel_runtime::egui_rect(*piece).contains(focus)),
                "the same object centre lands in the usable picture, although its world-space target offset rotates"
            );
        } else {
            assert_eq!(fitted.target, centre, "an unmeasured host keeps the world-space centre");
        }
    }
}

fn navigator_layout_fixture(measured: bool, render: bool) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    if render {
        crate::render_workspace::enter(&mut h.app, true).unwrap();
        h.app.run("view.render_stage", json!({"stage":"frame"})).unwrap();
        h.app.run("render.output.size", json!({"width":400,"height":1600})).unwrap();
    }
    h.frames(4);
    if !measured {
        crate::panel_runtime::enable_host_specimen(&mut h.app, "docks").unwrap();
    } else if !render {
        let viewport = h.app.viewport.rect.unwrap();
        h.app.viewport.host_windows =
            Some(vec![Rect::from_min_max(pos2(viewport.left() + 550.0, viewport.top()), pos2(viewport.right(), viewport.bottom() - 300.0))]);
    }
    assert!(h.app.universal_panel_host_enabled());
    assert_eq!(h.app.universal_panel_frame().is_some(), measured);
    h
}

#[test]
fn a_floating_dialog_over_the_corner_covers_the_view_controls_instead_of_moving_them() {
    // A dialog such as Parameters dragged over the axis view sits on top of it (#24928).
    let mut h = navigator_layout_fixture(true, false);
    let ctx = h.ctx.clone();
    h.app.viewport.host_windows = Some(Vec::new());
    crate::viewport::refresh_layout(&mut h.app, &ctx);
    let clear = h.app.viewport.layout.clone().unwrap();
    assert!(clear.axis_view.is_positive(), "the axis view is shown");
    let view = h.app.viewport.rect.unwrap();
    let dialog = Rect::from_min_max(pos2(view.right() - 320.0, view.top()), pos2(view.right(), view.top() + 360.0));
    assert!(dialog.intersects(clear.axis_view), "the dialog covers the corner");
    h.app.viewport.host_windows = Some(vec![dialog]);
    crate::viewport::refresh_layout(&mut h.app, &ctx);
    let covered = h.app.viewport.layout.clone().unwrap();
    assert_eq!(covered.axis_view, clear.axis_view, "the axis view keeps its place under the dialog");
    assert_eq!(covered.navigation, clear.navigation, "the navigation bar keeps its place");
    assert_eq!(covered.confirm, clear.confirm);
    let usable = covered.usable.unwrap();
    assert!(usable.obstacles.contains(&crate::panel_runtime::logical_rect(dialog)), "fitting still avoids the dialog");
    assert!(!covered.drawable.intersect(dialog).is_positive(), "the room for the model is beside the dialog: {:?}", covered.drawable);
}

/// The axis view, the open dialog and the top of the room below the ribbon, after a few frames.
fn axis_view_and_dialog(h: &mut Harness) -> (Rect, Rect, f32) {
    h.frames(6);
    let dialog = h.app.viewport.dialog_rect.expect("the dialog is drawn");
    let axis = h.app.viewport.layout.as_ref().unwrap().axis_view;
    assert!(axis.is_positive(), "the axis view is shown");
    (axis, dialog, crate::shell::tool_drag_rect(&h.app, h.app.viewport.rect.unwrap()).top())
}

#[test]
fn edit_frame_member_keeps_the_axis_view_to_its_left_and_takes_the_full_height() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (c, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Frame", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}})),
    ] {
        let r = h.call("engine.execute", json!({"command": c, "params": p}));
        assert_eq!(r["ok"], true, "{c}: {r}");
    }
    let member = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(member);
    h.frames_after_preview(10);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Frame(_))), "Edit Frame Member is open");
    let (axis, dialog, top) = axis_view_and_dialog(&mut h);
    assert_top_left_of(axis, dialog);
    assert!((dialog.top() - top).abs() <= 1.0, "the dialog starts at the top of the room below the ribbon, {top}: {dialog:?}");
}

/// The axis view sits at the top of the view, right against the left of `beside`.
pub(crate) fn assert_top_left_of(axis: Rect, beside: Rect) {
    let gap = solidcraft_theme::Tokens::get().space_4;
    assert!((axis.right() - (beside.left() - gap)).abs() <= 1.0, "the axis view is right against the left of {beside:?}: {axis:?}");
    assert!(axis.top() <= beside.top() + gap + 1.0, "the axis view is at the top, not below: {axis:?} {beside:?}");
}

/// Beside a dialog that takes the view's full height, the axis view goes to the top of the view
/// right against the dialog's left, also where the free spot nearest the corner is below a short
/// dialog or right of one standing away from the edge; with no room left of it, it stays put.
#[test]
fn the_axis_view_goes_top_left_of_a_full_height_dialog_whatever_its_shape() {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, 34.0), pos2(1600.0, 1000.0));
    let placed = |dialog: Rect| {
        let usable = resolve_usable_region(logical_rect(viewport), &[logical_rect(dialog)]).unwrap();
        let general = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, Rect::NOTHING, true);
        let general_axis = general.axis_view;
        (general_axis, general.axis_left_of(Some(dialog)).axis_view)
    };
    let short = Rect::from_min_max(pos2(1300.0, 34.0), pos2(1600.0, 200.0));
    let off_the_edge = Rect::from_min_max(pos2(1000.0, 34.0), pos2(1300.0, 900.0));
    for dialog in [short, off_the_edge] {
        let (general, axis) = placed(dialog);
        assert!(general.top() >= dialog.bottom() || general.left() >= dialog.right(), "the nearest free spot is below or right: {general:?}");
        assert_top_left_of(axis, dialog);
    }
    // Something already on the wanted spot (a tall window left of a short dialog): the axis view
    // goes on along the top to the left of it, never below the dialog or right of it.
    let usable = resolve_usable_region(logical_rect(viewport), &[logical_rect(short), logical_rect(off_the_edge)]).unwrap();
    let axis = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, Rect::NOTHING, true)
        .axis_left_of(Some(short))
        .axis_view;
    assert_top_left_of(axis, off_the_edge);
    let too_wide = Rect::from_min_max(pos2(60.0, 34.0), pos2(1600.0, 200.0));
    let (general, axis) = placed(too_wide);
    assert!(axis.is_positive());
    assert_eq!(axis, general, "with no room left of the dialog the axis view keeps its general place");
}

#[test]
fn other_dialogs_stay_below_the_axis_view_in_the_corner() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.frames(4);
    let corner = h.app.viewport.layout.as_ref().unwrap().axis_view;
    h.app.start("solid.extrude");
    assert!(h.app.dialog.is_some(), "Extrude is open");
    let (axis, dialog, _) = axis_view_and_dialog(&mut h);
    assert_eq!(axis, corner, "the axis view keeps the corner");
    assert!(dialog.top() >= axis.bottom() - 1.0, "the dialog starts below the axis view: {axis:?} {dialog:?}");
}

#[test]
fn navigator_front_probe_shares_zoom_in_measured_and_unmeasured_hosts() {
    for measured in [false, true] {
        let mut h = navigator_layout_fixture(measured, false);
        for perspective in [false, true] {
            h.app.ui.perspective = perspective;
            h.app.ui.auto_ortho_faces = false;
            for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
                assert_navigator_shared_zoom(&h.app, Camera { up, fov: 0.95, ..Default::default() });
            }
        }
    }
}

#[test]
fn navigator_render_keeps_the_authored_lens_and_picture() {
    for measured in [false, true] {
        let mut h = navigator_layout_fixture(measured, true);
        for fov in [0.0, 0.95] {
            // Host framing uses the authored lens even when Design preferences disagree.
            h.app.ui.perspective = fov == 0.0;
            h.app.ui.auto_ortho_faces = false;
            assert_ne!(h.app.view_fov(), fov);
            let layout = h.app.viewport.layout.as_ref().unwrap();
            let picture = crate::render_workspace::picture_layout(&h.app, layout);
            let outer = h.app.viewport.rect.unwrap();
            assert!(picture.viewport.width() < outer.width(), "the portrait frame must exercise a distinct projection");
            for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
                assert_navigator_shared_zoom(&h.app, Camera { up, fov, ..Default::default() });
            }
        }
        if measured {
            h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
            h.frames(4);
            assert!(!crate::render_workspace::shot::overlay_visible(&h.app));
            let layout = h.app.viewport.layout.as_ref().unwrap();
            let usable = crate::shell::host_usable(&h.app).unwrap();
            let picture = crate::render_workspace::host_picture_layout(&h.app, layout, &usable).unwrap();
            let painted = crate::scenario::rect_of("render:product:frame").unwrap();
            assert!(painted.width() < h.app.viewport.rect.unwrap().width());
            assert_eq!(picture.viewport, painted, "host Fit and Centre must use the painted portrait even without guides");
        }
    }
}

#[test]
fn host_picture_projection_clips_real_controls_and_refuses_invalid_domains() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, 34.0), pos2(1400.0, 950.0));
    let picture = Rect::from_min_max(pos2(420.0, 160.0), pos2(980.0, 860.0));
    let outside = Rect::from_min_size(pos2(0.0, 34.0), vec2(1400.0, 100.0));
    let crossing = Rect::from_min_size(pos2(300.0, 300.0), vec2(220.0, 120.0));
    let usable = resolve_usable_region(logical_rect(viewport), &[logical_rect(outside), logical_rect(crossing)]).unwrap();
    let mut layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, Rect::NOTHING, false);
    layout.navigation = Rect::from_min_size(pos2(900.0, 800.0), vec2(200.0, 40.0));
    let projection = host_projection_layout(&layout, &usable, picture).unwrap();
    let region = projection.usable.as_ref().unwrap();
    assert_eq!(projection.viewport, picture);
    assert_eq!(egui_rect(region.domain), picture);
    assert_eq!(region.obstacles.len(), 2, "only real intersections remain");
    assert!(region.obstacles.contains(&logical_rect(crossing.intersect(picture))));
    assert!(region.obstacles.contains(&logical_rect(layout.navigation.intersect(picture))));
    assert!(region.obstacles.iter().all(|rect| picture.contains_rect(egui_rect(*rect))));
    assert_eq!(layout.viewport, viewport, "preparing a fit never changes the canvas");
    for invalid in [
        Rect::NOTHING,
        Rect::from_min_size(picture.min, vec2(0.0, 1.0)),
        viewport.expand(1.0),
        Rect::from_min_size(pos2(f32::NAN, 0.0), vec2(10.0, 10.0)),
    ] {
        assert!(host_projection_layout(&layout, &usable, invalid).is_none());
    }
}

#[test]
fn host_picture_fit_keeps_product_lens_and_padded_corners_in_the_picture_contour() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, 34.0), pos2(1400.0, 950.0));
    // A 40 px inset leaves 1320 × 836 px: portrait 1:4 and landscape 12:5 frames.
    for size in [vec2(209.0, 836.0), vec2(1320.0, 550.0)] {
        let picture = Rect::from_center_size(viewport.center(), size);
        let obstacle = Rect::from_min_size(picture.min, picture.size() * 0.25);
        let usable = resolve_usable_region(logical_rect(viewport), &[logical_rect(obstacle)]).unwrap();
        let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, Rect::NOTHING, false);
        let projection = host_projection_layout(&layout, &usable, picture).unwrap();
        let region = projection.usable.as_ref().unwrap();
        for fov in [0.0, 0.95] {
            for bounds in [
                Aabb3 { min: Vec3::new(-60.0, -15.0, -2.0), max: Vec3::new(60.0, 15.0, 2.0) },
                Aabb3 { min: Vec3::ZERO, max: Vec3::new(100.0, 0.0, 0.0) },
            ] {
                let camera = Camera { fov, ..Default::default() };
                let fitted = fit_host_bounds(camera, &bounds, &projection, region, camera.fov, 1.0).unwrap();
                assert_eq!(fitted.fov, fov);
                let radius = (bounds.diagonal() + bounds.center().dist(fitted.target)).max(fitted.half_height() * 2.0).max(10.0);
                let mut footprint = Rect::NOTHING;
                for x in [bounds.min.x, bounds.max.x] {
                    for y in [bounds.min.y, bounds.max.y] {
                        for z in [bounds.min.z, bounds.max.z] {
                            let (x, y, depth) =
                                fitted.to_screen(Vec3::new(x, y, z), f64::from(picture.width()), f64::from(picture.height()), radius).unwrap();
                            assert!((0.0..=1.0).contains(&depth));
                            footprint.extend_with(pos2(picture.left() + x as f32, picture.top() + y as f32));
                        }
                    }
                }
                assert!(
                    region.contains_rect(logical_rect(footprint.expand(solidcraft_theme::Tokens::get().space_4))),
                    "{footprint:?} in {:?}",
                    egui_rect(region.domain)
                );
            }
        }
    }
}

#[test]
fn host_picture_centring_keeps_distance_and_selected_focus_at_the_product_lens() {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, 34.0), pos2(1200.0, 900.0));
    let picture = Rect::from_min_max(pos2(420.0, 180.0), pos2(780.0, 800.0));
    let obstacle = Rect::from_min_size(picture.min, vec2(100.0, 180.0));
    let usable = resolve_usable_region(logical_rect(viewport), &[logical_rect(obstacle)]).unwrap();
    let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, Rect::NOTHING, false);
    let projection = host_projection_layout(&layout, &usable, picture).unwrap();
    let safe = projection.usable.as_ref().unwrap();
    let bounds = Aabb3 { min: Vec3::new(-20.0, -10.0, 0.0), max: Vec3::new(20.0, 10.0, 0.0) };
    for fov in [0.0, 0.95] {
        for distance in [2.0, 500.0] {
            let camera = Camera { distance, fov, target: bounds.center(), ..Default::default() };
            let centred = centre_host_camera(camera, Some(&bounds), &projection, safe, camera.fov).unwrap();
            assert_eq!(centred.distance.to_bits(), distance.to_bits());
            assert_eq!(centred.fov, fov);
            let (x, y, _) = centred.to_screen(camera.target, f64::from(picture.width()), f64::from(picture.height()), 2000.0).unwrap();
            let focus = pos2(picture.left() + x as f32, picture.top() + y as f32);
            assert!(picture.contains(focus) && !obstacle.contains(focus));
        }
    }
    let tiny = Rect::from_min_size(picture.min, vec2(4.0, 4.0));
    let projection = host_projection_layout(&layout, &usable, tiny).unwrap();
    assert!(fit_host_bounds(Camera::default(), &bounds, &projection, projection.usable.as_ref().unwrap(), 0.0, 1.0).is_none());
}

fn layout(viewport: Rect, docks: &[Rect], scale: f32, style: crate::prefs::NavigatorStyle, visible: bool) -> Layout {
    let navigation = if visible { default_bar(viewport, crate::navigation::NavCaps::MODEL) } else { Rect::NOTHING };
    Layout::with_content(viewport, viewport, docks, scale, style, egui::Vec2::ZERO, navigation)
}

#[test]
fn render_focus_compass_keeps_clear_of_an_exit_chip_on_either_side() {
    let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0));
    let content = Rect::from_min_max(pos2(0.0, 104.0), viewport.max);
    let navigation = default_bar(content, crate::navigation::NavCaps::RENDER);
    for x in [8.0, 1250.0] {
        let chip = Rect::from_min_size(pos2(x, content.top()), vec2(142.0, 40.0));
        use crate::panel_runtime::{logical_rect, resolve_usable_region};
        let usable = resolve_usable_region(logical_rect(content), &[logical_rect(chip)]).unwrap();
        let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, navigation, true);
        assert!(layout.axis_view.is_positive() && layout.navigation.is_positive());
        assert!(!layout.axis_view.intersect(chip).is_positive());
        assert!(content.contains_rect(layout.axis_view));
        assert!(content.contains_rect(layout.navigation));
    }
}

#[test]
fn thin_rotated_bounds_fit_using_the_original_full_projection() {
    for (width, height, scale) in [(1400.0, 900.0, 1.0), (700.0, 450.0, 2.0), (700.0, 360.0, 2.0), (900.0, 720.0, 1.0)] {
        let vp = Rect::from_min_max(pos2(250.0, crate::toolbar::APP_BAR_HEIGHT + crate::toolbar::RIBBON_HEIGHT), pos2(width, height - 30.0));
        let dock = Rect::from_min_max(pos2(width - 205.0, vp.top()), vp.max);
        let layout = layout(vp, &[dock], scale, crate::prefs::NavigatorStyle::Axes, true);
        assert!(layout.drawable.width() >= 80.0 && layout.drawable.height() >= 30.0, "{layout:?}");
        assert!(layout.axis_view.is_positive() && layout.navigation.is_positive(), "{layout:?}");
        assert!(!layout.drawable.intersect(dock).is_positive());
        assert!(!layout.axis_view.intersect(layout.navigation).is_positive());
        // Parallel, the default angle, and the ends of the Field of view preference (#5364).
        for fov in [0.0, 0.6, 15f64.to_radians(), 90f64.to_radians()] {
            for view in [StandardView::Top, StandardView::Iso, StandardView::Right] {
                let mut cam = Camera::default();
                cam.set_view(view);
                let bounds = Aabb3 { min: Vec3::new(-30.0, -1.0, -2.0), max: Vec3::new(70.0, 2.0, 3.0) };
                let fit = fit_bounds(cam, &bounds, &layout, fov).unwrap();
                assert_eq!((cam.yaw, cam.pitch, cam.up), (fit.yaw, fit.pitch, fit.up));
                assert_eq!(fit_bounds(fit, &bounds, &layout, fov).unwrap(), fit);
                let mut effective = fit;
                effective.fov = fov;
                let radius = (bounds.diagonal() * 0.5 + bounds.center().dist(fit.target)).max(effective.half_height() * 2.0).max(10.0);
                for x in [bounds.min.x, bounds.max.x] {
                    for y in [bounds.min.y, bounds.max.y] {
                        for z in [bounds.min.z, bounds.max.z] {
                            let (sx, sy, depth) =
                                effective.to_screen(Vec3::new(x, y, z), f64::from(vp.width()), f64::from(vp.height()), radius).unwrap();
                            assert!((0.0..=1.0).contains(&depth));
                            assert!(layout.drawable.contains(pos2(vp.left() + sx as f32, vp.top() + sy as f32)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn measured_palette_fit_exposes_endpoints_and_layout_changes_preserve_manual_view() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[20,0]]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        // At 2× the window is 550 points wide: room for Sketch Options once the Browser gives way.
        for (scale, width, height) in [(1.0, 1400.0, 900.0), (2.0, 1100.0, 475.0), (2.0, 1100.0, 385.0), (1.0, 900.0, 720.0)] {
            h.call("ui.prefs", json!({"ui_scale":scale}));
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.settle();
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            h.app.fit_view();
            h.settle();
            let layout = h.app.viewport.layout.as_ref().unwrap();
            let palette = h.app.viewport.palette_rect.unwrap();
            let usable = layout.usable.as_ref().expect("shared usable region");
            assert!(!usable.free.is_empty(), "{layout:?}");
            assert!(layout.navigation.is_positive(), "{layout:?}");
            assert!(palette.width() <= 260.0, "{palette:?}");
            let projection = crate::viewport::projection(&h.app, layout.viewport);
            for point in [Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)] {
                let p = projection.to_screen(point).unwrap();
                assert!(usable.free.iter().any(|piece| crate::panel_runtime::egui_rect(*piece).contains(p)), "endpoint {p:?} outside {usable:?}");
                assert!(!palette.contains(p));
                assert!(!layout.axis_view.contains(p));
                assert!(!layout.navigation.contains(p));
            }
            let fitted = h.app.cam;
            h.app.fit_view();
            h.settle();
            assert_eq!(h.app.cam, fitted);
            h.app.cancel_view_animation();
            h.app.cam.pan(13.0, -19.0, 500.0);
            let manual = h.app.cam;
            h.call("ui.resize", json!({"width":width+20.0,"height":height}));
            h.settle();
            assert_eq!(h.app.cam, manual);
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }
}

#[test]
fn hostile_or_empty_fit_keeps_the_existing_camera_valid() {
    let cam = Camera::default();
    let measured = layout(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)), &[], 1.0, crate::prefs::NavigatorStyle::Axes, true);
    assert!(fit_bounds(cam, &Aabb3::EMPTY, &measured, 0.0).is_none());
    let bad = Aabb3 { min: Vec3::new(f64::NAN, 0.0, 0.0), max: Vec3::new(1.0, 1.0, 1.0) };
    assert!(fit_bounds(cam, &bad, &measured, 0.6).is_none());
    let mut app = crate::SolveApp::new(Default::default(), Default::default());
    let tiny = layout(Rect::from_min_size(pos2(0.0, 0.0), vec2(5.0, 5.0)), &[], 1.0, crate::prefs::NavigatorStyle::Axes, true);
    app.viewport.layout = Some(tiny);
    let bounds = Aabb3 { min: Vec3::ZERO, max: Vec3::new(20.0, 1.0, 1.0) };
    assert_eq!(app.fitted_bounds(cam, &bounds), cam);
}

#[test]
fn host_fit_uses_the_actual_contour_and_model_extent_with_the_full_projection() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, crate::toolbar::APP_BAR_HEIGHT), pos2(1400.0, 1000.0));
    let obstacles = [
        Rect::from_min_max(viewport.min, pos2(1400.0, 130.0)),
        Rect::from_min_size(pos2(0.0, 130.0), vec2(260.0, 170.0)),
        Rect::from_min_size(pos2(1180.0, 130.0), vec2(220.0, 300.0)),
        Rect::from_min_size(pos2(500.0, 340.0), vec2(220.0, 160.0)),
    ];
    let usable = resolve_usable_region(logical_rect(viewport), &obstacles.map(logical_rect)).unwrap();
    assert!(usable.free.iter().any(|piece| egui_rect(*piece).contains(pos2(100.0, 700.0))), "the short-panel gap is part of the retained contour");
    for style in [crate::prefs::NavigatorStyle::Axes] {
        let navigation = bar_rect(viewport);
        let layout = Layout::host_with_axis(viewport, &usable, style, egui::Vec2::ZERO, navigation, true);
        assert_eq!(layout.viewport, viewport);
        assert!(layout.navigation.is_positive() && layout.axis_view.is_positive());
        for control in [layout.navigation, layout.axis_view] {
            assert!(usable.contains_rect(logical_rect(control)));
            assert!(obstacles.iter().all(|obstacle| !control.intersect(*obstacle).is_positive()));
        }
        assert!(!layout.axis_view.expand(solidcraft_theme::Tokens::get().space_4).intersect(layout.navigation).is_positive());
        for bounds in [
            Aabb3 { min: Vec3::new(-90.0, -5.0, -2.0), max: Vec3::new(110.0, 5.0, 2.0) },
            Aabb3 { min: Vec3::new(-5.0, -90.0, -2.0), max: Vec3::new(5.0, 110.0, 2.0) },
        ] {
            for view in [StandardView::Top, StandardView::Iso] {
                for fov in [0.0, 0.6] {
                    let mut cam = Camera::default();
                    cam.set_view(view);
                    let fitted = fit_host_bounds(cam, &bounds, &layout, &usable, fov, 1.0).unwrap();
                    assert_eq!((fitted.yaw, fitted.pitch, fitted.up), (cam.yaw, cam.pitch, cam.up));
                    assert_eq!(fit_host_bounds(fitted, &bounds, &layout, &usable, fov, 1.0).unwrap(), fitted);
                    let mut effective = fitted;
                    effective.fov = fov;
                    let radius = (bounds.diagonal() * 0.5 + bounds.center().dist(fitted.target)).max(effective.half_height() * 2.0).max(10.0);
                    let mut projected = Rect::NOTHING;
                    for x in [bounds.min.x, bounds.max.x] {
                        for y in [bounds.min.y, bounds.max.y] {
                            for z in [bounds.min.z, bounds.max.z] {
                                let (sx, sy, depth) = effective
                                    .to_screen(Vec3::new(x, y, z), f64::from(viewport.width()), f64::from(viewport.height()), radius)
                                    .unwrap();
                                assert!((0.0..=1.0).contains(&depth));
                                projected.extend_with(pos2(viewport.left() + sx as f32, viewport.top() + sy as f32));
                            }
                        }
                    }
                    assert!(viewport.contains_rect(projected));
                    assert!(
                        obstacles.iter().all(|obstacle| !projected.intersect(*obstacle).is_positive()),
                        "the entire model footprint must clear short panels and floating holes: {projected:?}"
                    );
                    assert!([layout.navigation, layout.axis_view, layout.confirm].iter().all(|control| !projected.intersect(*control).is_positive()));
                }
            }
        }
    }
}

#[test]
fn host_fit_keeps_narrow_parts_centred_across_window_sizes() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    use solidcraft_engine::panels::{Point, Size};
    let bounds = Aabb3 { min: Vec3::new(-8.5, -8.5, 0.0), max: Vec3::new(8.5, 8.5, 40.0) };
    for size in [vec2(1000.0, 720.0), vec2(1280.0, 720.0), vec2(1474.0, 1009.0), vec2(1896.0, 1030.0)] {
        let viewport = Rect::from_min_max(pos2(0.0, crate::toolbar::APP_BAR_HEIGHT), pos2(size.x, size.y));
        for (panels, middle) in [
            (vec![], viewport.center()),
            (vec![Rect::from_min_size(viewport.min, vec2(260.0, viewport.height()))], pos2((260.0 + size.x) * 0.5, viewport.center().y)),
            (
                vec![
                    Rect::from_min_max(viewport.min, pos2(size.x, 130.0)),
                    Rect::from_min_size(pos2(0.0, 130.0), vec2(260.0, 220.0)),
                    Rect::from_min_max(pos2(0.0, size.y - 50.0), viewport.max),
                ],
                // The room beside a short Browser spans two free sweep pieces.
                pos2((260.0 + size.x) * 0.5, (130.0 + size.y - 50.0) * 0.5),
            ),
            (
                // The same left dock split into enough panels to use the bounded search fallback.
                (0..18)
                    .map(|i| {
                        Rect::from_min_max(
                            pos2(0.0, viewport.top() + viewport.height() * i as f32 / 18.0),
                            pos2(260.0, viewport.top() + viewport.height() * (i + 1) as f32 / 18.0),
                        )
                    })
                    .collect(),
                pos2((260.0 + size.x) * 0.5, viewport.center().y),
            ),
        ] {
            let usable = resolve_usable_region(logical_rect(viewport), &panels.iter().copied().map(logical_rect).collect::<Vec<_>>()).unwrap();
            let bar = bar_rect(viewport);
            let navigation = usable
                .place_footprint(
                    Size { width: bar.width(), height: bar.height() },
                    Point { x: bar.center().x, y: bar.center().y },
                    solidcraft_theme::Tokens::get().space_4,
                )
                .unwrap();
            let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, egui_rect(navigation), true);
            assert!(layout.navigation.is_positive() && layout.axis_view.is_positive());
            for view in [StandardView::Front, StandardView::Iso] {
                for fov in [0.0, 0.6] {
                    let mut camera = Camera::default();
                    camera.set_view(view);
                    let fitted = fit_host_bounds(camera, &bounds, &layout, &usable, fov, 1.0).unwrap();
                    let effective = Camera { fov, ..fitted };
                    let radius = (bounds.diagonal() + bounds.center().dist(fitted.target)).max(effective.half_height() * 2.0).max(10.0);
                    let project = |point| {
                        let (x, y, _) = effective.to_screen(point, f64::from(viewport.width()), f64::from(viewport.height()), radius).unwrap();
                        pos2(viewport.left() + x as f32, viewport.top() + y as f32)
                    };
                    let centre = project(bounds.center());
                    assert!(centre.distance(middle) < 0.01, "{size:?}, panels={panels:?}, {view:?}, fov={fov}: {centre:?} vs {middle:?}");
                    assert!(framing_centre(camera, &bounds, &layout).unwrap().distance(centre) < 0.01, "Fit and navigation use the same centre");
                    let projection = host_projection_layout(&layout, &usable, viewport).unwrap();
                    assert_eq!(
                        fit_host_bounds(camera, &bounds, &projection, projection.usable.as_ref().unwrap(), fov, 1.0).unwrap(),
                        fitted,
                        "baking controls into the projection must retain the panel-only centre"
                    );
                    let mut footprint = Rect::NOTHING;
                    for x in [bounds.min.x, bounds.max.x] {
                        for y in [bounds.min.y, bounds.max.y] {
                            for z in [bounds.min.z, bounds.max.z] {
                                footprint.extend_with(project(Vec3::new(x, y, z)));
                            }
                        }
                    }
                    assert!(
                        layout.usable.as_ref().unwrap().contains_rect(logical_rect(footprint.expand(solidcraft_theme::Tokens::get().space_8 - 0.01)))
                    );
                }
            }
        }
    }
}

#[test]
fn host_fit_finds_other_room_when_a_control_covers_the_panel_centre() {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 720.0));
    let usable = resolve_usable_region(logical_rect(viewport), &[]).unwrap();
    let confirm = Rect::from_center_size(viewport.center(), vec2(120.0, 80.0));
    let layout = Layout::host_with_retained_confirm(viewport, &usable, crate::prefs::NavigatorStyle::Axes, confirm, Rect::NOTHING, false);
    let bounds = Aabb3 { min: Vec3::new(-8.5, -8.5, 0.0), max: Vec3::new(8.5, 8.5, 40.0) };
    let mut camera = Camera::default();
    camera.set_view(StandardView::Front);
    let room = host_framing_room(camera, &bounds, &layout, &usable).expect("a covered centre still leaves fitting room elsewhere");
    assert!(layout.usable.as_ref().unwrap().contains_rect(logical_rect(room.expand(solidcraft_theme::Tokens::get().space_8 - 0.01))));
    assert!(!confirm.contains(room.center()));
    assert!(fit_host_bounds(camera, &bounds, &layout, &usable, 0.0, 1.0).is_some());
}

#[test]
fn host_fit_keeps_thin_and_degenerate_model_footprints_padded_at_both_scales() {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    for scale in [1.0, 2.0] {
        let ctx = crate::fonts::test_context();
        ctx.set_pixels_per_point(scale);
        crate::test_support::frame(
            &ctx,
            egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 1000.0))), focused: true, ..Default::default() },
            |ui| {
                assert_eq!(ui.ctx().pixels_per_point(), scale);
                let viewport = Rect::from_min_max(pos2(0.0, crate::toolbar::APP_BAR_HEIGHT), ui.ctx().content_rect().max);
                let obstacles = [
                    Rect::from_min_max(viewport.min, pos2(1400.0, 130.0)),
                    Rect::from_min_size(pos2(0.0, 130.0), vec2(260.0, 170.0)),
                    Rect::from_min_size(pos2(1180.0, 130.0), vec2(220.0, 300.0)),
                    Rect::from_min_size(pos2(500.0, 340.0), vec2(220.0, 160.0)),
                ];
                let usable = resolve_usable_region(logical_rect(viewport), &obstacles.map(logical_rect)).unwrap();
                let layout =
                    Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, bar_rect(viewport), true);
                let all_obstacles = obstacles
                    .iter()
                    .copied()
                    .chain([layout.navigation, layout.axis_view, layout.confirm].into_iter().filter(|rect| rect.is_positive()))
                    .map(logical_rect)
                    .collect::<Vec<_>>();
                let safe = resolve_usable_region(logical_rect(viewport), &all_obstacles).unwrap();
                for extent in [Vec3::new(100.0, 0.0, 0.0), Vec3::new(0.0, 100.0, 0.0), Vec3::new(100.0, 1e-9, 0.0), Vec3::new(1e-9, 100.0, 0.0)] {
                    let bounds = Aabb3 { min: extent * -0.5, max: extent * 0.5 };
                    for fov in [0.0, 0.6] {
                        let mut cam = Camera::default();
                        cam.set_view(StandardView::Top);
                        let fitted = fit_host_bounds(cam, &bounds, &layout, &usable, fov, 1.0)
                            .expect("a line or near-flat extent must still fit with clearance");
                        assert_eq!((fitted.yaw, fitted.pitch, fitted.up, fitted.fov), (cam.yaw, cam.pitch, cam.up, cam.fov));
                        let mut effective = fitted;
                        effective.fov = fov;
                        let radius = (bounds.diagonal() * 0.5 + bounds.center().dist(fitted.target)).max(effective.half_height() * 2.0).max(10.0);
                        let mut projected = Rect::NOTHING;
                        for x in [bounds.min.x, bounds.max.x] {
                            for y in [bounds.min.y, bounds.max.y] {
                                for z in [bounds.min.z, bounds.max.z] {
                                    let (sx, sy, depth) = effective
                                        .to_screen(Vec3::new(x, y, z), f64::from(viewport.width()), f64::from(viewport.height()), radius)
                                        .unwrap();
                                    assert!((0.0..=1.0).contains(&depth));
                                    projected.extend_with(pos2(viewport.left() + sx as f32, viewport.top() + sy as f32));
                                }
                            }
                        }
                        assert!(projected.is_finite());
                        let padding = solidcraft_theme::Tokens::get().space_8;
                        let padded = projected.expand(padding - 0.01);
                        assert!(
                            safe.contains_rect(logical_rect(padded)),
                            "{scale}x thin extent {extent:?} needs its full projected clearance: {padded:?}"
                        );
                        assert!(all_obstacles.iter().all(|obstacle| !padded.intersect(crate::panel_runtime::egui_rect(*obstacle)).is_positive()));
                    }
                }
            },
        );
    }
}

#[test]
fn explicit_host_centring_preserves_zoom_and_only_falls_back_to_the_selected_focus() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, crate::toolbar::APP_BAR_HEIGHT), pos2(1000.0, 700.0));
    let obstacles = [Rect::from_min_size(pos2(0.0, viewport.top()), vec2(260.0, 220.0)), Rect::from_min_size(pos2(450.0, 300.0), vec2(180.0, 160.0))];
    let usable = resolve_usable_region(logical_rect(viewport), &obstacles.map(logical_rect)).unwrap();
    let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, bar_rect(viewport), true);
    let safe = layout.usable.as_ref().unwrap();
    let bounds = Aabb3 { min: Vec3::new(0.0, 0.0, 10.0), max: Vec3::new(40.0, 30.0, 10.0) };
    for fov in [0.0, 0.6] {
        for distance in [2.0, 500.0] {
            let mut camera = Camera::default();
            camera.set_view(StandardView::Top);
            camera.target = Vec3::new(20.0, 15.0, 10.0);
            camera.distance = distance;
            camera.fov = fov;
            let focus = camera.target;
            let centred = centre_host_camera(camera, Some(&bounds), &layout, &usable, fov).unwrap();
            assert_eq!(centred.distance.to_bits(), camera.distance.to_bits(), "centring must never silently zoom out an oversized selection");
            assert_eq!(centred.fov.to_bits(), camera.fov.to_bits());
            assert_eq!((centred.yaw, centred.pitch, centred.roll, centred.up), (camera.yaw, camera.pitch, camera.roll, camera.up));
            let radius = (bounds.diagonal().max(camera.half_height()).max(10.0)) * 2.0;
            let project = |point| {
                let (x, y, _) = centred.to_screen(point, f64::from(viewport.width()), f64::from(viewport.height()), radius).unwrap();
                pos2(viewport.left() + x as f32, viewport.top() + y as f32)
            };
            let selected = project(focus);
            assert!(safe.free.iter().any(|piece| egui_rect(*piece).contains(selected)));
            assert!(obstacles.iter().all(|obstacle| !obstacle.contains(selected)));
            if distance == 500.0 {
                let mut footprint = Rect::NOTHING;
                for x in [bounds.min.x, bounds.max.x] {
                    for y in [bounds.min.y, bounds.max.y] {
                        footprint.extend_with(project(Vec3::new(x, y, 10.0)));
                    }
                }
                assert!(safe.contains_rect(logical_rect(footprint)), "when the current zoom fits, the complete selected footprint lands safely");
            }
        }
    }
}

/// A short arc about the focus, 100 away: both are in view where the zoom has room for them, and
/// closer up, where it hasn't, the arc is.
#[test]
fn explicit_host_centring_keeps_the_focus_of_an_arc_in_view_where_both_fit() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    let viewport = Rect::from_min_max(pos2(0.0, crate::toolbar::APP_BAR_HEIGHT), pos2(1000.0, 700.0));
    let obstacles = [Rect::from_min_size(pos2(0.0, viewport.top()), vec2(260.0, 220.0)), Rect::from_min_size(pos2(450.0, 300.0), vec2(180.0, 160.0))];
    let usable = resolve_usable_region(logical_rect(viewport), &obstacles.map(logical_rect)).unwrap();
    let layout = Layout::host_with_axis(viewport, &usable, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, bar_rect(viewport), true);
    let safe = layout.usable.as_ref().unwrap();
    let focus = Vec3::new(0.0, 0.0, 10.0);
    let arc = Aabb3 { min: Vec3::new(99.0, -5.0, 10.0), max: Vec3::new(100.0, 5.0, 10.0) };
    for fov in [0.0, 0.6] {
        // The view is over 300 high at the first distance, and less than 75 wide at the second.
        for (distance, both) in [(500.0, true), (60.0, false)] {
            let mut camera = Camera::default();
            camera.set_view(StandardView::Top);
            (camera.target, camera.distance, camera.fov) = (focus, distance, fov);
            let centred = centre_host_camera(camera, Some(&arc), &layout, &usable, fov).unwrap();
            assert_eq!(centred.distance.to_bits(), camera.distance.to_bits());
            let project = |point| {
                let (x, y, _) = centred.to_screen(point, f64::from(viewport.width()), f64::from(viewport.height()), 2000.0).unwrap();
                pos2(viewport.left() + x as f32, viewport.top() + y as f32)
            };
            let mut footprint = Rect::NOTHING;
            for point in [arc.min, arc.max] {
                footprint.extend_with(project(point));
            }
            assert!(safe.contains_rect(logical_rect(footprint)), "{fov} {distance}: {footprint:?}");
            let shown = safe.free.iter().any(|piece| egui_rect(*piece).contains(project(focus)));
            assert_eq!(shown, both, "{fov} {distance}");
        }
    }
}

#[test]
fn host_normal_to_keeps_distance_and_selection_while_generic_view_follow_remains_exact() {
    for scale in [1.0, 2.0] {
        for perspective in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.look_at_anim = false;
            h.call("ui.resize", json!({"width":1400,"height":900}));
            h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
            h.settle();
            h.ctx.set_pixels_per_point(scale);
            crate::panel_runtime::enable_host_specimen(&mut h.app, "docks").unwrap();
            h.frames(3);
            let body = h.app.session.model.state().bodies[0].clone();
            let face = (0..body.body.face_count()).find(|index| body.body.planar_face(*index).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
            let focus = Vec3::new(20.0, 15.0, 10.0);
            h.app.run("select.set", json!({"items":[{"type":"face","body":body.name,"index":face,"point":focus}]})).unwrap();
            let selection = h.app.session.selection.clone();
            h.app.ui.perspective = perspective;
            h.app.cam.distance = 2.0;
            h.app.cam.fov = if perspective { 0.6 } else { 0.0 };
            h.app.cam.target = Vec3::new(-50.0, -50.0, 0.0);
            let distance = h.app.cam.distance.to_bits();
            let lens = h.app.cam.fov.to_bits();
            h.app.start("view.normal_to");
            h.settle();
            assert_eq!(h.app.cam.distance.to_bits(), distance);
            assert_eq!(h.app.cam.fov.to_bits(), lens);
            assert!(h.app.cam.back().dist(Vec3::Z) < 1e-6);
            assert_eq!(h.app.session.selection, selection);
            let viewport = h.app.viewport.rect.unwrap();
            let point = crate::viewport::projection(&h.app, viewport).to_screen(focus).unwrap();
            assert!(
                h.app
                    .viewport
                    .layout
                    .as_ref()
                    .unwrap()
                    .usable
                    .as_ref()
                    .unwrap()
                    .free
                    .iter()
                    .any(|piece| crate::panel_runtime::egui_rect(*piece).contains(point)),
                "an oversized selection keeps zoom while placing its selected focus safely"
            );
            let mut requested = h.app.cam;
            requested.target = Vec3::new(123.0, 456.0, 7.0);
            requested.distance = 17.0;
            h.app.session.camera = Some(requested);
            h.app.follow_view_request(false);
            h.frames(2);
            assert_eq!(h.app.cam, requested, "generic apply/replay must not acquire an implicit centring offset");
        }
    }
}

#[test]
fn legacy_usable_space_does_not_silently_ignore_obstacles_after_sixteen() {
    let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let mut obstacles = (0..20).map(|index| Rect::from_min_size(pos2(index as f32 * 40.0, 0.0), vec2(20.0, 20.0))).collect::<Vec<_>>();
    let late = Rect::from_min_size(pos2(820.0, 0.0), vec2(180.0, 180.0));
    obstacles.push(late);
    let room = free_rect(viewport, &obstacles);
    assert!(room.is_positive() && room.area() > 100000.0);
    assert!(obstacles.iter().all(|obstacle| !room.intersect(*obstacle).is_positive()));
    for scale in [1.0, 2.0] {
        let layout =
            Layout::with_content(viewport, viewport, &obstacles, scale, crate::prefs::NavigatorStyle::Axes, egui::Vec2::ZERO, bar_rect(viewport));
        assert_eq!(layout.viewport, viewport);
        assert!(layout.drawable.is_positive());
        assert!(obstacles.iter().all(|obstacle| !layout.drawable.intersect(*obstacle).is_positive()));
        assert_eq!(layout.navigation, bar_rect(viewport), "legacy callers retain their supplied measured navigation policy");
    }
}

/// `free_rect` remembers its recent answers (it ran several times a frame with the same inputs):
/// the same view and overlays get the same room, and a moved or added overlay a new one.
#[test]
fn free_rect_remembers_answers_only_for_the_same_overlays() {
    let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let panel = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0));
    let first = free_rect(viewport, &[panel]);
    assert_eq!(first, Rect::from_min_max(pos2(300.0, 0.0), pos2(1000.0, 600.0)));
    assert_eq!(free_rect(viewport, &[panel]), first, "the same inputs, the same answer");
    let wider = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0));
    assert_eq!(free_rect(viewport, &[wider]), Rect::from_min_max(pos2(400.0, 0.0), pos2(1000.0, 600.0)), "a moved overlay is searched again");
    let bar = Rect::from_min_size(pos2(0.0, 500.0), vec2(1000.0, 100.0));
    assert_eq!(free_rect(viewport, &[panel, bar]), Rect::from_min_max(pos2(300.0, 0.0), pos2(1000.0, 500.0)), "an added overlay too");
    for _ in 0..20 {
        assert_eq!(free_rect(viewport, &[panel]), first, "evicted answers are worked out again the same");
        let _ = free_rect(viewport, &[Rect::from_min_size(pos2(0.0, 0.0), vec2(f32::from(rand_like()), 10.0))]);
    }
}

/// A different small width each call (no clock, no randomness): fills the remembered answers.
fn rand_like() -> u8 {
    thread_local!(static N: std::cell::Cell<u8> = const { std::cell::Cell::new(1) });
    N.with(|n| {
        n.set(n.get().wrapping_mul(37).wrapping_add(11) | 1);
        n.get()
    })
}

#[test]
fn fit_home_animation_and_manual_takeover_use_one_layout_solution() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":1})).unwrap();
        h.settle();
        for view in ["fit", "home"] {
            h.app.preferences.navigation.look_at_anim = false;
            h.app.animate_view(view);
            h.settle();
            let immediate = h.app.cam;
            h.app.cam.pan(50.0, 10.0, 400.0);
            h.app.preferences.navigation.look_at_anim = true;
            h.app.animate_view(view);
            h.settle();
            assert_eq!(h.app.cam, immediate);
        }
        h.app.fit_view();
        h.app.cancel_view_animation();
        h.app.cam.pan(7.0, 13.0, 400.0);
        let takeover = h.app.cam;
        h.settle();
        assert_eq!(h.app.cam, takeover);
    }
}

#[test]
fn measured_navigator_targets_home_and_drag_work_beside_the_palette_at_hidpi() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        for style in [crate::prefs::NavigatorStyle::Axes] {
            // At 2× the window is 550 points wide: room for Sketch Options once the Browser gives way.
            for (scale, width, height) in [(1.0, 900.0, 720.0), (2.0, 1100.0, 475.0), (2.0, 1100.0, 385.0)] {
                let mut h = Harness::new();
                h.call("ui.set", json!({"layout":mode}));
                h.call("ui.prefs", json!({"navigator_style":style}));
                h.app.preferences.navigation.look_at_anim = false;
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":1})).unwrap();
                h.call("ui.prefs", json!({"ui_scale":scale}));
                h.call("ui.resize", json!({"width":width,"height":height}));
                h.app.fit_view();
                h.settle();
                let baseline = h.app.session.doc.to_json();
                let undo = h.app.session.undo.len();
                h.call("ui.view", json!({"view":"front"}));
                let layout = h.app.viewport.layout.as_ref().unwrap().clone();
                let palette = h.app.viewport.palette_rect.unwrap();
                if !layout.axis_view.is_positive() {
                    assert!(layout.navigation.is_positive());
                    assert!(crate::scenario::rect_of("axis_view:outer").is_none());
                    assert_eq!(h.app.session.doc.to_json(), baseline);
                    assert_eq!(h.app.session.undo.len(), undo);
                    continue;
                }
                let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
                let home = crate::scenario::rect_of("axis_view:home").unwrap();
                assert_eq!(outer, layout.axis_view);
                assert!(outer.contains_rect(home));
                assert!(layout.viewport.contains_rect(outer));
                assert!(!outer.intersect(palette).is_positive(), "the navigator clears Sketch Options: {outer:?} / {palette:?}");
                let usable = crate::shell::host_usable(&h.app).unwrap();
                assert!(usable.contains_rect(crate::panel_runtime::logical_rect(outer)));
                assert!(!layout.navigation.intersect(outer).is_positive());
                let z = crate::scenario::handle_at("axis_view:z").unwrap();
                assert!(outer.contains(z));
                h.call("ui.click", json!({"x":z.x,"y":z.y}));
                assert!(h.app.cam.back().dist(Vec3::Z) < 1e-5);
                let z = crate::scenario::handle_at("axis_view:z").unwrap();
                h.call("ui.click", json!({"x":z.x,"y":z.y}));
                assert!(h.app.cam.back().dist(-Vec3::Z) < 1e-5);
                h.call("ui.view", json!({"view":"front"}));
                h.app.viewport.nav = Some(crate::viewport::NavMode::Pan);
                // The circle is edge-on from the front. After the fit the target sits a little off its
                // plane, and in the 2x window at 475 high the circle's line falls under the view's
                // centre, so the turn would take that target as lost and move it to the circle's near
                // edge (`found_target`). Put it on the plane, where it is not lost, to test the drag alone.
                h.app.cam.target = Vec3::ZERO;
                let before = h.app.cam;
                let c = h.app.viewport.layout.as_ref().unwrap().axis_view.center();
                h.call("ui.drag", json!({"x0":c.x,"y0":c.y,"x1":c.x+24.0,"y1":c.y+8.0,"steps":8}));
                assert!((h.app.cam.yaw - before.yaw - 24.0 * 0.008).abs() < 1e-6);
                assert!((h.app.cam.pitch - before.pitch - 8.0 * 0.008).abs() < 1e-6);
                assert_eq!(h.app.cam.target, before.target);
                assert_eq!(h.app.cam.distance, before.distance);
                assert!(h.app.viewport.axis_drag.is_none());
                assert!(h.app.viewport.boxsel.is_none());
                let home = crate::scenario::handle_at("axis_view:home").unwrap();
                h.call("ui.click", json!({"x":home.x,"y":home.y}));
                let mut iso = h.app.cam;
                iso.set_view(StandardView::Iso);
                assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (iso.yaw, iso.pitch));
                assert_eq!(h.app.session.doc.to_json(), baseline);
                assert_eq!(h.app.session.undo.len(), undo);
                assert!(h.app.session.selection.is_empty());
            }
        }
    }
}

#[test]
fn turn_around_button_reverses_the_view_and_can_restore_the_old_navigator() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        for (width, height, scale) in [(1280, 720, 1.0), (720, 480, 1.0), (1000, 720, 1.5)] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout":mode}));
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.call("ui.prefs", json!({"navigator_style":"axes","navigator_fit":false,"look_at_anim":false,"ui_scale":scale}));
            let before = Camera { yaw: 0.8, pitch: 0.6, roll: 0.4, distance: 123.0, target: Vec3::new(4.0, 5.0, 6.0), ..Default::default() };
            h.app.cam = before;
            h.frames(2);
            let document = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let turn = crate::scenario::rect_of("axis_view:turn_around").unwrap();
            let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
            let home = crate::scenario::rect_of("axis_view:home").unwrap();
            assert!(outer.contains_rect(turn) && !turn.intersects(home));
            h.call("ui.move", json!({"x":turn.center().x,"y":turn.center().y}));
            assert_eq!(h.output.cursor_icon, egui::CursorIcon::PointingHand);
            h.call("ui.click", json!({"x":turn.center().x,"y":turn.center().y}));
            assert!(h.app.cam.back().dist(-before.back()) < 1e-9);
            assert!(h.app.cam.basis().1.dist(before.basis().1) < 1e-9);
            assert_eq!((h.app.cam.target, h.app.cam.distance, h.app.cam.fov), (before.target, before.distance, before.fov));
            h.call("ui.click", json!({"x":turn.center().x,"y":turn.center().y}));
            assert!(h.app.cam.back().dist(before.back()) < 1e-9 && h.app.cam.basis().0.dist(before.basis().0) < 1e-9);
            assert_eq!(h.app.session.doc.to_json(), document);
            assert_eq!(h.app.session.undo.len(), undo);
            assert!(h.app.session.selection.is_empty());
            h.call("ui.prefs", json!({"navigator_turn_around":false}));
            assert!(crate::scenario::rect_of("axis_view:turn_around").is_none());
            assert_eq!(crate::scenario::rect_of("axis_view:home"), Some(home), "hiding the new button restores the old layout");
        }
    }
}

#[test]
fn turn_around_clicks_compose_with_the_animation_target_and_keep_fitting_and_locks() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"navigator_fit":false,"look_at_anim":true}));
    let before = Camera { yaw: 0.8, pitch: 0.6, roll: 0.4, distance: 123.0, ..Default::default() };
    h.app.cam = before;
    h.frames(2);
    let at = crate::scenario::handle_at("axis_view:turn_around").unwrap();
    let tap = |h: &mut Harness| {
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(at, pressed));
        }
    };
    tap(&mut h);
    let first = h.app.cam_anim.unwrap();
    assert!(first.is_screen_up_turn() && first.to.back().dist(-before.back()) < 1e-9);
    tap(&mut h);
    let second = h.app.cam_anim.unwrap();
    assert!(second.is_screen_up_turn() && second.to.back().dist(before.back()) < 1e-9, "a second quick click reverses the pending view");
    h.settle();
    assert!(h.app.cam.back().dist(before.back()) < 1e-9);
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.preferences.navigation.navigator_fit = true;
    h.app.run("view.navigate", json!({"camera":before,"action":"turn_around","fit":true})).unwrap();
    assert!(h.app.pending_fit.is_some());
    h.frame();
    assert!(h.app.pending_fit.is_none());
    assert!(h.app.cam_anim.unwrap().is_screen_up_turn(), "the measured fit retains the turn's interpolation");
    h.settle();
    assert_navigator_shared_zoom(&h.app, h.app.cam);
    h.app.ui.view_angles_lock_yaw = true;
    h.app.ui.view_angles_lock_pitch = true;
    h.app.ui.view_angles_lock_roll = true;
    let locked = h.app.cam;
    h.app.run("view.navigate", json!({"camera":locked,"action":"turn_around"})).unwrap();
    h.settle();
    assert!(h.app.cam.back().dist(locked.back()) < 1e-9 && h.app.cam.basis().1.dist(locked.basis().1) < 1e-9);
}

#[test]
fn turn_around_is_only_offered_to_the_focused_tiled_view() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1100}));
    h.call("ui.prefs", json!({"navigator_style":"axes","navigator_turn_around":true,"navigator_fit":false,"look_at_anim":true}));
    let first = h.app.docs.views.active().id;
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    let other = h.app.docs.views.tiles().unwrap().views().into_iter().find(|id| *id != first).unwrap();
    for focused in [first, other] {
        if h.app.docs.views.active().id != focused {
            assert!(crate::documents::focus_view(&mut h.app, focused));
        }
        h.frames(2);
        assert_eq!(h.app.viewport.cards.len(), 1);
        assert_eq!(crate::scenario::handles("axis_view:home").len(), 2, "both views draw their compass");
        let chips = crate::scenario::handles("axis_view:turn_around");
        assert_eq!(chips.len(), 1, "only the focused view offers the animated turn");
        let at = chips[0].1;
        assert!(h.app.viewport.rect.unwrap().contains(at));
        assert!(h.app.viewport.cards.iter().all(|(_, rect)| !rect.contains(at)));
        let unfocused = if focused == first { other } else { first };
        let untouched = h.app.docs.views.get(unfocused).unwrap().spec.unwrap().camera;
        let before = h.app.cam;
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(at, pressed));
        }
        let animation = h.app.cam_anim.expect("the focused view retains its turn animation");
        assert!(animation.is_screen_up_turn());
        assert!(animation.to.back().dist(-before.back()) < 1e-9);
        h.settle();
        assert!(h.app.cam.back().dist(-before.back()) < 1e-9);
        assert!(h.app.cam.basis().1.dist(before.basis().1) < 1e-9);
        assert_eq!(h.app.docs.views.get(unfocused).unwrap().spec.unwrap().camera, untouched);
    }
}

#[test]
fn screen_up_policy_leaves_other_view_animations_unchanged() {
    use crate::SolveApp;
    use solidcraft_viewport::{CameraAnim, ease_in_out};
    let from = Camera { roll: 0.4, ..Default::default() };
    let mut to = from;
    to.rotate_in_view(Vec3::new(0.0, 0.8, 0.0));
    let generic = CameraAnim::new(from, to, 0.0);
    assert!(!generic.is_screen_up_turn());
    for fraction in [0.0, 0.2, 0.5, 0.8] {
        assert_eq!(generic.sample(generic.duration * fraction).0, Camera::interpolate(&from, &to, ease_in_out(fraction)));
    }
    for to in [Camera { up: solidcraft_viewport::UpAxis::Y, ..to }, Camera { roll: to.roll + 0.3, ..to }, Camera { yaw: f64::NAN, ..to }] {
        let fallback = SolveApp::screen_up_turn(CameraAnim::new(from, to, 0.0));
        assert!(!fallback.is_screen_up_turn(), "different or invalid screen-up directions keep the ordinary path");
        if to.is_valid() {
            // Compared with the same animation left alone, sampled at the same moment: both take
            // the same arithmetic, so they match exactly. Against `Camera::interpolate` at the
            // fraction itself, the time round trip can change the last digits (#23130).
            let reference = CameraAnim::new(from, to, 0.0);
            let now = reference.duration * 0.4;
            assert_eq!(fallback.sample(now), reference.sample(now), "the fallback is the ordinary animation");
        }
    }
}

#[test]
fn immediate_standard_view_cancels_fit_before_the_measured_frame() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.app.cam.set_view(StandardView::Iso);
        h.app.fit_view();
        assert!(h.app.pending_fit.is_some(), "Fit awaits the measured overlay frame");
        let mut front = h.app.cam;
        front.set_view(StandardView::Front);
        h.call("ui.view", json!({"view":"front"}));
        h.settle();
        assert!(h.app.pending_fit.is_none());
        assert_eq!(h.app.cam, front, "the later frame must keep the explicitly requested view");
        assert_eq!(h.app.session.doc.to_json(), baseline);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn navigation_anchors_ignore_positioned_resized_and_covering_dialogs() {
    for (width, height, scale) in [(1400.0, 900.0, 1.0), (700.0, 450.0, 2.0), (700.0, 360.0, 2.0)] {
        let vp = Rect::from_min_max(pos2(250.0, crate::toolbar::APP_BAR_HEIGHT + crate::toolbar::RIBBON_HEIGHT), pos2(width, height - 30.0));
        let baseline = layout(vp, &[], scale, crate::prefs::NavigatorStyle::Axes, true);
        assert!(baseline.axis_view.is_positive() && baseline.navigation.is_positive());
        assert_eq!(baseline.axis_view.right_top(), vp.right_top());
        assert_eq!(baseline.navigation.center().x, vp.center().x);
        assert_eq!(baseline.navigation.bottom(), vp.bottom() - 7.0);
        let cases = [
            vec![Rect::from_min_max(pos2(width - 220.0, vp.top() + 120.0), vp.max)],
            vec![Rect::from_min_size(vp.min, vec2(210.0, 170.0))],
            vec![Rect::from_center_size(vp.center(), vec2(250.0, 180.0)), Rect::from_min_size(vp.min, vec2(70.0, 120.0))],
            vec![vp],
        ];
        for docks in cases {
            let measured = layout(vp, &docks, scale, crate::prefs::NavigatorStyle::Axes, true);
            assert_eq!(measured.axis_view, baseline.axis_view, "{docks:?}");
            assert_eq!(measured.navigation, baseline.navigation, "{docks:?}");
            assert!(vp.contains_rect(measured.axis_view));
            assert!(vp.contains_rect(measured.navigation));
        }
    }
}

#[test]
fn opening_different_command_dialogs_keeps_measured_navigation_usable() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.settle();
        let axis = crate::scenario::rect_of("axis_view:outer").unwrap();
        let nav = crate::scenario::rect_of("nav:outer").unwrap();
        let camera = h.app.cam;
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        for command in ["solid.extrude", "solid.fillet", "inspect.measure"] {
            h.app.start(command);
            h.settle();
            assert!(h.app.dialog.is_some(), "{command}");
            let dialog = h.app.viewport.dialog_rect.expect("dialog must be measured");
            let layout = h.app.viewport.layout.as_ref().unwrap();
            let usable = crate::shell::host_usable(&h.app).unwrap();
            for (key, bounds) in [("axis_view:outer", layout.axis_view), ("nav:outer", layout.navigation)] {
                assert_eq!(crate::scenario::rect_of(key), Some(bounds), "{command}: {key}");
                assert!(usable.contains_rect(crate::panel_runtime::logical_rect(bounds)), "{command}: {key} fits the usable region");
                assert!(!dialog.intersect(bounds).is_positive(), "{command}: {key} clears the editor");
            }
            assert_eq!(h.app.cam, camera);
            let pan = crate::scenario::handle_at("nav:slot:pan").unwrap();
            assert!(layout.navigation.contains(pan) && !dialog.contains(pan));
            h.app.viewport.nav = None;
            h.call("ui.click", json!({"x":pan.x,"y":pan.y}));
            assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Pan), "measured navigation stays usable beside {command}");
            h.app.dialog = None;
            h.settle();
            assert_eq!(crate::scenario::rect_of("axis_view:outer").unwrap(), axis);
            assert_eq!(crate::scenario::rect_of("nav:outer").unwrap(), nav);
        }
        assert_eq!(h.app.session.doc.to_json(), baseline);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

/// OK and Cancel in the view's corner (#6709): the pair holds the content's top right corner and
/// the axis view moves down below it, clear of the pair and the navigation bar; without
/// the pair (or without room for it) nothing moves.
#[test]
fn the_corner_pair_takes_the_top_right_and_the_view_navigator_moves_below_it() {
    let corner = vec2(92.0, 48.0);
    for style in [crate::prefs::NavigatorStyle::Axes] {
        for (width, height) in [(1400.0, 900.0), (700.0, 450.0), (310.0, 240.0), (160.0, 160.0), (90.0, 50.0)] {
            let vp = Rect::from_min_size(pos2(20.0, 30.0), vec2(width, height));
            let content = Rect::from_min_max(pos2(vp.left() + width * 0.25, vp.top()), vp.max);
            let bar = bar_rect(content);
            let plain = Layout::with_content(vp, content, &[], 1.0, style, egui::Vec2::ZERO, bar);
            let held = Layout::with_content(vp, content, &[], 1.0, style, corner, bar);
            assert!(!plain.confirm.is_positive(), "{plain:?}");
            assert_eq!(held.navigation, plain.navigation, "the navigation bar never moves");
            assert!(!held.axis_view.intersect(held.navigation).is_positive(), "{held:?}");
            if !held.confirm.is_positive() {
                assert_eq!(held.axis_view, plain.axis_view, "no room for the pair: {held:?}");
                continue;
            }
            assert_eq!(held.confirm.size(), corner);
            assert!(content.contains_rect(held.confirm), "{held:?}");
            assert_eq!((held.confirm.right(), held.confirm.top()), (content.right() - 8.0, content.top() + 8.0));
            assert!(!held.drawable.intersect(held.confirm).is_positive(), "fit keeps the model clear of it");
            if held.axis_view.is_positive() {
                assert!(held.axis_view.top() >= held.confirm.bottom(), "{style:?} {width}x{height}: {held:?}");
                assert_eq!(held.axis_view.right(), content.right());
                assert!(content.contains_rect(held.axis_view));
            }
        }
    }
    let roomy = Layout::with_content(
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0)),
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0)),
        &[],
        1.0,
        crate::prefs::NavigatorStyle::Axes,
        corner,
        bar_rect(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))),
    );
    assert!(roomy.confirm.is_positive() && roomy.axis_view.is_positive(), "{roomy:?}");
}

/// The pair in the running app: shown only with the preference and while a dialog is open, the
/// axis view clear of it, and the pointer over it reaching neither picking nor navigation.
#[test]
fn the_corner_pair_follows_the_dialog_and_keeps_the_pointer_from_the_model() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.settle();
        let axis = crate::scenario::rect_of("axis_view:outer").unwrap();
        h.app.start("solid.fillet");
        h.settle();
        assert!(crate::scenario::rect_of("view:confirm").is_none(), "off by default");
        let axis_with_dialog = crate::scenario::rect_of("axis_view:outer").unwrap();
        assert!(!axis_with_dialog.intersect(h.app.viewport.dialog_rect.unwrap()).is_positive());
        h.call("ui.prefs", json!({"view_confirm_corner": true}));
        h.settle();
        let pair = crate::scenario::rect_of("view:confirm").expect("the pair while a dialog is open");
        let moved = crate::scenario::rect_of("axis_view:outer").unwrap();
        assert!(!moved.intersect(pair).is_positive(), "{mode:?}: the measured navigator clears the pair");
        let usable = crate::shell::host_usable(&h.app).unwrap();
        assert!(usable.contains_rect(crate::panel_runtime::logical_rect(moved)));
        assert!(crate::shell::covered(&h.app, pair.center()), "one of the shell's covered rects");
        let dialog = h.app.viewport.dialog_rect.unwrap();
        assert!(!dialog.intersects(pair), "{mode:?}: {dialog:?} / {pair:?}");
        let (ok, cancel) = (crate::scenario::rect_of("view:confirm:ok").unwrap(), crate::scenario::rect_of("view:confirm:cancel").unwrap());
        assert!(pair.contains_rect(ok) && pair.contains_rect(cancel) && ok.right() < cancel.left(), "the check, then the cross in the corner");
        assert!(ok.width() >= 40.0 && ok.height() >= 40.0, "large enough to hit easily");
        h.step(&json!({"move":[pair.center().x, pair.center().y]})).unwrap();
        assert_eq!(h.app.viewport.mouse, None, "{mode:?}: the model under the pair never sees the pointer");
        h.app.dialog = None;
        h.settle();
        assert!(crate::scenario::rect_of("view:confirm").is_none(), "gone with the dialog");
        assert_eq!(crate::scenario::rect_of("axis_view:outer"), Some(axis), "{mode:?}: the axis view returns");
    }
}

#[test]
fn tiny_viewports_never_overlap_navigation_and_axis_view() {
    for width in [39.0, 40.0, 90.0, 120.0, 160.0, 310.0] {
        for height in [30.0, 80.0, 130.0, 160.0, 240.0] {
            let vp = Rect::from_min_size(pos2(20.0, 30.0), vec2(width, height));
            let clear = layout(vp, &[], 1.0, crate::prefs::NavigatorStyle::Axes, true);
            let covered = layout(vp, &[vp], 1.0, crate::prefs::NavigatorStyle::Axes, true);
            assert_eq!(clear.axis_view, covered.axis_view);
            assert_eq!(clear.navigation, covered.navigation);
            assert!(!clear.axis_view.intersect(clear.navigation).is_positive());
            for control in [clear.axis_view, clear.navigation] {
                if control.is_positive() {
                    assert!(vp.contains_rect(control), "{clear:?}");
                }
            }
        }
    }
}

#[test]
fn floating_fit_uses_the_measured_browser_and_history_cards_at_each_size() {
    for (width, height) in [(1400, 900), (900, 720), (700, 475)] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.settle();
        h.app.fit_view();
        h.settle();
        let layout = h.app.viewport.layout.as_ref().unwrap();
        let usable = layout.usable.as_ref().expect("shared usable region");
        for name in ["browser:card", "history:card"] {
            let card = crate::scenario::rect_of(name).unwrap();
            assert!(layout.viewport.contains_rect(card), "{name}: {card:?} {layout:?}");
            assert!(usable.obstacles.contains(&crate::panel_runtime::logical_rect(card)), "{name}: {card:?} {layout:?}");
        }
        let projection = crate::viewport::projection(&h.app, layout.viewport);
        for x in [0.0, 40.0] {
            for y in [0.0, 30.0] {
                for z in [0.0, 20.0] {
                    let projected = projection.to_screen(Vec3::new(x, y, z)).unwrap();
                    assert!(
                        usable.free.iter().any(|piece| crate::panel_runtime::egui_rect(*piece).contains(projected)),
                        "projected corner {projected:?} falls outside {usable:?}"
                    );
                }
            }
        }
    }
}

fn click_nav_mode(h: &mut Harness, mode: NavMode) {
    let slot = match mode {
        NavMode::Orbit => "orbit",
        NavMode::Pan => "pan",
        NavMode::Zoom => "zoom",
    };
    let p = crate::scenario::handle_at(&format!("nav:slot:{slot}")).unwrap();
    h.call("ui.click", json!({"x":p.x,"y":p.y}));
}

#[test]
fn escape_ends_nav_bar_modes_and_left_drag_stops_moving_the_camera() {
    for mode in [NavMode::Pan, NavMode::Orbit, NavMode::Zoom] {
        let mut h = Harness::new();
        h.settle();
        click_nav_mode(&mut h, mode);
        assert_eq!(h.app.viewport.nav, Some(mode));
        click_nav_mode(&mut h, mode);
        assert_eq!(h.app.viewport.nav, None, "clicking the active button still toggles it off");
        click_nav_mode(&mut h, mode);
        let p = h.app.viewport.layout.as_ref().unwrap().drawable.center();
        let drag = json!({"x0":p.x,"y0":p.y,"x1":p.x+40.0,"y1":p.y+25.0,"steps":8});
        let before = h.app.cam;
        h.call("ui.drag", drag.clone());
        assert_ne!(h.app.cam, before, "{mode:?}: the active mode moves the camera");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.viewport.nav, None, "{mode:?}");
        let stopped = h.app.cam;
        h.call("ui.drag", drag);
        assert_eq!(h.app.cam, stopped, "{mode:?}: Escape restores normal left-drag behavior");
    }
}

#[test]
fn escape_ends_navigation_before_cancelling_a_dialog() {
    let mut h = Harness::new();
    h.app.start("inspect.measure");
    h.settle();
    assert!(h.app.dialog.is_some());
    click_nav_mode(&mut h, NavMode::Pan);
    assert_eq!(h.app.viewport.nav, Some(NavMode::Pan));
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(h.app.viewport.nav, None);
    assert!(h.app.dialog.is_some(), "ending navigation keeps the dialog open");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none(), "Escape without navigation still cancels the dialog");
}

/// #22918: moving the view from empty space keeps an open Extrude as it was, and its preview
/// stays shown while the view moves. This holds for every drag a mouse preset binds and for
/// Ctrl+left orbit, which every preset has, though Ctrl is also the key that hides the preview
/// to pick what it covers. OpenSCAD's left drag orbits here as it does with no window open.
#[test]
fn moving_the_view_keeps_an_open_extrude_and_its_preview() {
    use crate::prefs::{NAV_PRESETS, NavButton};
    use egui::{Event, Modifiers, PointerButton};
    let mut failed = Vec::new();
    for preset in NAV_PRESETS {
        let mut drags: Vec<(PointerButton, Modifiers)> = preset
            .bindings
            .iter()
            .filter_map(|b| {
                let button = match b.button {
                    NavButton::Left => PointerButton::Primary,
                    NavButton::Middle => PointerButton::Middle,
                    NavButton::Right => PointerButton::Secondary,
                    _ => return None,
                };
                let ctrl = b.keys.ctrl;
                Some((button, Modifiers { shift: b.keys.shift, alt: b.keys.alt, ctrl, command: ctrl, mac_cmd: false }))
            })
            .collect();
        drags.push((PointerButton::Primary, Modifiers { ctrl: true, command: true, ..Modifiers::NONE }));
        for (button, modifiers) in drags {
            let case = format!("{}: {button:?} drag with {modifiers:?}", preset.id);
            let (mut h, from) = extrude_open_with_preview(preset.id, &case);
            let picked = h.app.dialog.as_ref().map(|d| d.items());
            let before = h.app.cam;
            let shown = |h: &Harness| h.app.preview.active && !h.app.preview.rolled_back;
            h.app.synthetic.extend([Event::PointerMoved(from), Event::PointerButton { pos: from, button, pressed: true, modifiers }]);
            h.app.synthetic.extend((1..=6).map(|k| Event::PointerMoved(from + egui::vec2(6.0, 4.0) * k as f32)));
            h.frames_after_preview(8);
            let shown_while_moving = shown(&h);
            let to = from + egui::vec2(36.0, 24.0);
            h.app.synthetic.push(Event::PointerButton { pos: to, button, pressed: false, modifiers });
            h.frames_after_preview(4);
            // Ctrl still held with the button let go hides the preview to pick what it covers, as before.
            let held_after = shown(&h);
            h.app.synthetic.extend([Event::ModifiersChanged(Modifiers::NONE), Event::PointerMoved(to)]);
            h.frames_after_preview(4);
            for (ok, what) in [
                (shown_while_moving, "the preview hides while the view moves"),
                (h.app.cam != before, "the drag does not move the view"),
                (h.app.dialog.as_ref().map(|d| d.items()) == picked, "Extrude loses its profile"),
                (held_after != modifiers.ctrl, "Ctrl held after the drag does not hide the preview for picking"),
                (shown(&h), "the preview is gone after the drag"),
            ] {
                if !ok {
                    failed.push(format!("{case}: {what}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// #22586: the section and path pickers must leave camera navigation available while
/// their inputs are incomplete, so hidden profiles and paths can be brought into view.
#[test]
fn loft_and_sweep_pickers_keep_orbit_pan_and_zoom_available() {
    use egui::{Event, Modifiers, PointerButton};
    for command in ["solid.loft", "solid.sweep"] {
        for (preset, button, modifiers) in [
            ("openscad", PointerButton::Primary, Modifiers::NONE),
            ("fusion", PointerButton::Middle, Modifiers::NONE),
            ("fusion", PointerButton::Middle, Modifiers::SHIFT),
        ] {
            let mut h = Harness::new();
            h.app.preferences.navigation.nav = preset.into();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            let sketch = h.app.session.model.state().sketches[0].feature;
            h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
            h.app.start(command);
            h.frames_after_preview(5);
            let picked = h.app.dialog.as_ref().expect(command).items();
            assert!(!picked.is_empty(), "{command}: the initial profile is selected");
            let rect = h.app.viewport.layout.as_ref().unwrap().drawable;
            let from = rect.center() + egui::vec2(-rect.width() * 0.3, rect.height() * 0.25);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            assert!(crate::viewport::pick(&h.app, &proj, from).is_empty());
            assert!(!crate::shell::covered(&h.app, from));
            let before = h.app.cam;
            h.app.synthetic.extend([
                Event::ModifiersChanged(modifiers),
                Event::PointerMoved(from),
                Event::PointerButton { pos: from, button, pressed: true, modifiers },
            ]);
            h.app.synthetic.extend((1..=6).map(|k| Event::PointerMoved(from + egui::vec2(6.0, 4.0) * k as f32)));
            h.frames_after_preview(8);
            let to = from + egui::vec2(36.0, 24.0);
            h.app.synthetic.push(Event::PointerButton { pos: to, button, pressed: false, modifiers });
            h.frames_after_preview(4);
            assert!(h.app.cam != before, "{command}: {preset} {modifiers:?} moves the view");
            let before_zoom = h.app.cam;
            h.app.synthetic.extend([
                Event::ModifiersChanged(Modifiers::NONE),
                Event::PointerMoved(to),
                Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 3.0),
                    modifiers: Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ]);
            h.frames_after_preview(4);
            assert!(h.app.cam != before_zoom, "{command}: the wheel zooms");
            assert_eq!(h.app.dialog.as_ref().expect(command).items(), picked, "navigation keeps the profile picks");
        }
    }
}

/// A harness with the navigation preset `nav` and Extrude open on a 10 x 10 mm rectangle, its
/// preview shown, and a point of empty space in the view.
fn extrude_open_with_preview(nav: &str, case: &str) -> (Harness, egui::Pos2) {
    let mut h = Harness::new();
    h.app.preferences.navigation.nav = nav.into();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0, 0],"p1":[10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.model.state().sketches[0].feature;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames_after_preview(5);
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.items().is_empty()), "{case}: Extrude opens with the profile");
    assert!(h.app.preview.active && !h.app.preview.rolled_back, "{case}: the preview shows");
    let rect = h.app.viewport.layout.as_ref().unwrap().drawable;
    let empty = rect.center() + egui::vec2(-rect.width() * 0.3, rect.height() * 0.25);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(crate::viewport::pick(&h.app, &proj, empty).is_empty() && !crate::shell::covered(&h.app, empty), "{case}: empty space");
    (h, empty)
}

/// #22918: the key that hides the preview to pick what it covers still hides it while no button
/// is down, also where that key moves the view without a button (Touchpad: Alt orbits).
#[test]
fn the_preview_reselect_key_without_a_button_still_hides_the_preview() {
    use egui::{Event, Modifiers};
    let (mut h, p) = extrude_open_with_preview(crate::prefs::TOUCHPAD_NAV, "touchpad");
    h.app.preferences.preview_reselect_modifier = crate::tool_modifiers::PreviewModifier::Alt;
    h.app.synthetic.extend([Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(p), Event::PointerMoved(p + egui::vec2(4.0, 0.0))]);
    h.frames_after_preview(4);
    assert!(h.app.preview.rolled_back, "Alt held with no button hides the preview for picking");
    h.app.synthetic.extend([Event::ModifiersChanged(Modifiers::NONE), Event::PointerMoved(p)]);
    h.frames_after_preview(4);
    assert!(h.app.preview.active && !h.app.preview.rolled_back, "letting Alt go shows the preview again");
}

#[test]
fn escape_ends_navigation_before_sketch_tools_and_does_not_count_as_a_finish_press() {
    let mut h = Harness::new();
    // Double Esc finishes a sketch only with its preference on (off by default).
    h.app.preferences.escape_twice_finishes_sketch = true;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
    h.app.start("sketch.line");
    h.settle();
    let sketch = h.app.session.active_sketch;
    click_nav_mode(&mut h, NavMode::Pan);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(h.app.viewport.nav, None);
    assert!(h.app.tool.is_some(), "ending navigation leaves the sketch tool active");
    assert!(h.app.last_escape.is_none());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Escape without navigation still cancels the tool");
    assert_eq!(h.app.session.active_sketch, sketch);
    // Cancel navigation with no tool: the next Escape must not finish the sketch.
    click_nav_mode(&mut h, NavMode::Pan);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(h.app.session.active_sketch, sketch);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(h.app.session.active_sketch, sketch);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.session.active_sketch.is_none(), "two ordinary quick Escapes still finish the sketch");
}

/// Home and Fit put the model in the middle of the view. The floating controls take room out of
/// it, so the model is drawn smaller and kept clear of them, but the room they leave over moves it
/// towards the middle of the view rather than the middle of the gap between them; a panel moves
/// the middle itself (#9195).
#[test]
fn a_fit_centres_the_model_in_the_view_and_is_moved_only_by_panels() {
    let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0));
    let bounds = Aabb3 { min: Vec3::new(-50.0, -50.0, -50.0), max: Vec3::new(50.0, 50.0, 50.0) };
    let centre = bounds.center();
    let on_screen = |cam: Camera, p: Vec3| {
        let radius = (bounds.diagonal() * 0.5 + centre.dist(cam.target)).max(cam.half_height() * 2.0).max(10.0);
        let (x, y, _) = cam.to_screen(p, f64::from(viewport.width()), f64::from(viewport.height()), radius).unwrap();
        pos2(viewport.left() + x as f32, viewport.top() + y as f32)
    };
    for style in [crate::prefs::NavigatorStyle::Axes] {
        // The compass and the navigation bar, and nothing else.
        let bare = layout(viewport, &[], 1.0, style, true);
        let cam = fit_bounds(Camera::default(), &bounds, &bare, 0.0).expect("framed");
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    let p = on_screen(cam, Vec3::new(x, y, z));
                    assert!(bare.drawable.contains(p), "{style:?}: the model is clear of the controls: {p:?} {bare:?}");
                }
            }
        }
        let middle = bare.middle.center();
        let gap = bare.drawable.center().distance(middle);
        let off = on_screen(cam, centre).distance(middle);
        assert!(off + 1.0 < gap, "{style:?}: nearer the middle of the view than the middle of the gap: {off} vs {gap}");
        // A panel down the left takes that part of the view away, so the middle moves right: the
        // camera's target moves the other way, against its right vector.
        let panel = Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 1000.0));
        let docked = layout(viewport, &[panel], 1.0, style, true);
        let moved = fit_bounds(Camera::default(), &bounds, &docked, 0.0).expect("framed");
        let right = moved.basis().0;
        assert!((moved.target - centre).dot(right) < -1.0, "{style:?}: a panel must move the model clear of it: {:?}", moved.target);
        // It is drawn smaller with the controls shown than with the whole view to itself.
        let empty = Layout::with_content(viewport, viewport, &[], 1.0, style, egui::Vec2::ZERO, Rect::NOTHING);
        let roomy = fit_bounds(Camera::default(), &bounds, &empty, 0.0).expect("framed");
        assert!(roomy.distance <= cam.distance + 1e-9, "{style:?}: controls must not make the model larger");
    }
}

/// #9943: dragging the orbit gizmo toward the window edge must not stall once the cursor hits
/// that edge: the drag warps the cursor back to the window centre and keeps orbiting while the
/// button is held.
#[test]
fn gizmo_orbit_keeps_tracking_after_the_cursor_hits_the_window_edge() {
    let mut h = Harness::new();
    h.call("ui.view", json!({"view": "front"}));
    h.settle();
    let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
    let c = outer.center();
    let home = h.ctx.viewport_rect().center();
    let edge = h.ctx.viewport_rect().max.x - 2.0;
    assert!(c.x < edge - 20.0 && home.x < edge - 20.0, "the gizmo and the centre sit clear of the edge");
    let press = |pressed: bool, at: egui::Pos2| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.app.synthetic.push(egui::Event::PointerMoved(c));
    h.app.synthetic.push(press(true, c));
    // Drag right until the cursor reaches the window's right edge.
    for k in 1..=3 {
        h.app.synthetic.push(egui::Event::PointerMoved(pos2((c.x + 40.0 * k as f32).min(edge), c.y)));
    }
    h.frames(8);
    assert!(h.app.viewport.axis_drag.is_some(), "the drag is still held");
    assert_eq!(h.app.viewport.axis_warp, Some(home), "the cursor was warped back to the window centre");
    // The OS echoes the warp: the pointer reappears at the centre without moving the view.
    let before = h.app.cam;
    h.app.synthetic.push(egui::Event::PointerMoved(home));
    h.frames(4);
    assert_eq!(h.app.cam, before, "the warp echo must not jump the view");
    assert!(h.app.viewport.axis_warp.is_none(), "the echo clears the pending warp");
    // The user keeps dragging right from the centre: the orbit keeps tracking past the edge.
    let yaw = h.app.cam.yaw;
    for k in 1..=5 {
        h.app.synthetic.push(egui::Event::PointerMoved(pos2(home.x + 30.0 * k as f32, home.y)));
    }
    h.frames(8);
    assert!((h.app.cam.yaw - yaw - 150.0 * 0.008).abs() < 1e-3, "the orbit kept tracking past the edge: {:?}", h.app.cam);
    // Releasing ends the drag cleanly.
    h.app.synthetic.push(press(false, pos2(home.x + 150.0, home.y)));
    h.frames(4);
    assert!(h.app.viewport.axis_drag.is_none());
    assert!(h.app.viewport.axis_warp.is_none());
}

/// #28233: `Layout::with_content_at` and `Layout::host_at` place the navigator in each corner
/// without overlapping the navigation bar, confirm pair, or panels, and stay inside the viewport
/// even on tiny screens.
#[test]
fn navigator_position_places_in_each_corner_without_overlap() {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    use crate::prefs::{NavigatorPosition, NavigatorSize, NavigatorStyle};

    // Test change: the corner is one part of the navigator to place, beside its type and size (#38988).
    let at = |style, position| Navigator { style, position, size: NavigatorSize::Normal };
    let vp = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
    let nav_bottom = bar_rect(vp);
    let nav_top = Rect::from_min_size(pos2(vp.center().x - nav_bottom.width() * 0.5, vp.top() + 8.0), nav_bottom.size());
    let confirm = vec2(92.0, 48.0);
    let left_panel = Rect::from_min_size(pos2(0.0, 0.0), vec2(240.0, 720.0));
    let bottom_panel = Rect::from_min_size(pos2(240.0, 660.0), vec2(1040.0, 60.0));
    let usable = resolve_usable_region(logical_rect(vp), &[logical_rect(left_panel), logical_rect(bottom_panel)]).unwrap();

    for style in NavigatorStyle::ALL {
        let mut content_centers = Vec::new();
        let mut host_centers = Vec::new();
        for pos in NavigatorPosition::ALL {
            for nav in [nav_bottom, nav_top] {
                let c_layout = Layout::with_content_at(vp, vp, &[], 1.0, at(style, pos), confirm, nav);
                assert!(c_layout.axis_view.is_positive(), "{style:?} {pos:?}");
                assert!(vp.contains_rect(c_layout.axis_view), "{style:?} {pos:?}");
                assert!(!c_layout.axis_view.intersect(nav).is_positive(), "{style:?} {pos:?}");
                assert!(!c_layout.axis_view.intersect(c_layout.confirm).is_positive(), "{style:?} {pos:?}");
                if pos.is_left() {
                    assert!(c_layout.axis_view.center().x < vp.center().x, "{style:?} {pos:?}");
                } else {
                    assert!(c_layout.axis_view.center().x > vp.center().x, "{style:?} {pos:?}");
                }
                if pos.is_top() {
                    assert!(c_layout.axis_view.center().y < vp.center().y, "{style:?} {pos:?}");
                } else {
                    assert!(c_layout.axis_view.center().y > vp.center().y, "{style:?} {pos:?}");
                }

                let h_layout = Layout::host_at(vp, &usable, at(style, pos), confirm, nav);
                assert!(h_layout.axis_view.is_positive(), "host {style:?} {pos:?}");
                assert!(vp.contains_rect(h_layout.axis_view), "host {style:?} {pos:?}");
                assert!(!h_layout.axis_view.intersect(left_panel).is_positive(), "host clears left panel {pos:?}");
                assert!(!h_layout.axis_view.intersect(bottom_panel).is_positive(), "host clears bottom panel {pos:?}");
                assert!(!h_layout.axis_view.intersect(h_layout.navigation).is_positive(), "host clears nav {pos:?}");
                assert!(!h_layout.axis_view.intersect(h_layout.confirm).is_positive(), "host clears confirm {pos:?}");
                assert!(usable.contains_rect(logical_rect(h_layout.axis_view)), "host usable contains axis {pos:?}");
                assert!(egui_rect(usable.domain).contains_rect(h_layout.axis_view));
            }
            content_centers.push(Layout::with_content_at(vp, vp, &[], 1.0, at(style, pos), egui::Vec2::ZERO, nav_bottom).axis_view.center());
            host_centers.push(Layout::host_at(vp, &usable, at(style, pos), egui::Vec2::ZERO, nav_bottom).axis_view.center());
        }
        // All four corners produce distinct positions.
        for i in 0..4 {
            for j in (i + 1)..4 {
                assert_ne!(content_centers[i], content_centers[j], "{style:?}: corners {i} and {j} must differ");
                assert_ne!(host_centers[i], host_centers[j], "host {style:?}: corners {i} and {j} must differ");
            }
        }
    }

    // Tiny viewports never overlap navigation or confirm in any corner.
    for pos in NavigatorPosition::ALL {
        for (width, height) in [(160.0, 140.0), (240.0, 180.0), (320.0, 200.0)] {
            let tiny = Rect::from_min_size(pos2(10.0, 20.0), vec2(width, height));
            let nav = bar_rect(tiny);
            let placed = Layout::with_content_at(tiny, tiny, &[], 1.0, at(NavigatorStyle::Axes, pos), confirm, nav);
            if placed.axis_view.is_positive() {
                assert!(tiny.contains_rect(placed.axis_view), "{pos:?} {width}x{height}");
                assert!(!placed.axis_view.intersect(nav).is_positive(), "{pos:?} {width}x{height}");
                assert!(!placed.axis_view.intersect(placed.confirm).is_positive(), "{pos:?} {width}x{height}");
            }
        }
    }
}

/// #38988: a size without room steps down to the next smaller one, never below Normal, so the
/// navigator is there wherever the Normal one is; Small stays Small.
#[test]
fn navigator_size_steps_down_where_it_has_no_room() {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    use crate::prefs::{NavigatorPosition, NavigatorSize, NavigatorStyle};

    for position in NavigatorPosition::ALL {
        // Room for the axes at 232, 174 and 116 points, and for none of them.
        for (side, chosen, drawn) in [
            (300.0, NavigatorSize::ExtraLarge, 232.0),
            (220.0, NavigatorSize::ExtraLarge, 174.0),
            (150.0, NavigatorSize::ExtraLarge, 116.0),
            (150.0, NavigatorSize::Large, 116.0),
            (300.0, NavigatorSize::Small, 92.8),
            (90.0, NavigatorSize::ExtraLarge, 0.0),
        ] {
            let vp = Rect::from_min_size(pos2(10.0, 20.0), vec2(side, side));
            let usable = resolve_usable_region(logical_rect(vp), &[]).unwrap();
            let navigator = Navigator { style: NavigatorStyle::Axes, position, size: chosen };
            let placed = [
                Layout::with_content_at(vp, vp, &[], 1.0, navigator, egui::Vec2::ZERO, Rect::NOTHING).axis_view,
                Layout::host_at(vp, &usable, navigator, egui::Vec2::ZERO, Rect::NOTHING).axis_view,
            ];
            for axis in placed {
                let width = if axis.is_positive() { axis.width() } else { 0.0 };
                assert!((width - drawn).abs() < 0.01, "{position:?} {chosen:?} in {side}: {axis:?}");
                assert!(drawn == 0.0 || vp.expand(0.01).contains_rect(axis), "{position:?} {chosen:?} in {side}: {axis:?}");
            }
        }
    }
}

/// #38988: at every size the axes and the custom navigator stay in their corner of the view, clear
/// of the panels, the navigation bar and the angles below them, and an axis tip, Home and a face
/// are clicked where they are drawn.
#[test]
fn navigator_sizes_keep_their_corner_and_their_targets() {
    use crate::prefs::{NavigatorPosition, NavigatorSize, NavigatorStyle};

    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.call("ui.prefs", json!({"look_at_anim": false, "show_view_angles": true}));
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.settle();
    let body_name = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.run("view.navigator", json!({"body": body_name, "arrows": true, "home": true})).unwrap();
    for style in NavigatorStyle::ALL {
        for position in NavigatorPosition::ALL {
            for size in NavigatorSize::ALL {
                let case = format!("{style:?} {position:?} {size:?}");
                h.call("ui.prefs", json!({"navigator_style": style, "navigator_position": position, "navigator_size": size}));
                h.call("ui.view", json!({"view": "home"}));
                h.settle();
                let vp = h.app.viewport.rect.expect("viewport rect");
                let outer = crate::scenario::rect_of("axis_view:outer").expect("navigator outer rect");
                assert!((outer.width() - crate::viewport::axis_view_size(style, size)).abs() < 0.01, "{case}: {outer:?}");
                assert!(vp.contains_rect(outer), "{case}: {outer:?} inside {vp:?}");
                assert_eq!(outer.center().x < vp.center().x, position.is_left(), "{case}");
                assert_eq!(outer.center().y < vp.center().y, position.is_top(), "{case}");
                let layout = h.app.viewport.layout.as_ref().expect("viewport layout");
                assert!(!outer.intersect(layout.navigation).is_positive(), "{case}: clears the navigation bar");
                let usable = crate::shell::host_usable(&h.app).unwrap();
                assert!(usable.contains_rect(crate::panel_runtime::logical_rect(outer)), "{case}: clears the panels");
                let readout = crate::scenario::rect_of("view_angles:readout").expect("the angles show in every corner");
                assert!(vp.contains_rect(readout) && !readout.intersect(outer).is_positive(), "{case}: {readout:?}");

                let home = h.app.cam.back();
                // The outer half of a target counts too, so its reach grows and shrinks with the drawing.
                let (target, reach) = match style {
                    NavigatorStyle::Axes => (crate::scenario::handle_at("axis_view:z").expect("Z tip"), 14.0 * size.scale()),
                    NavigatorStyle::Custom => {
                        let faces = crate::scenario::count_of("body_gizmo:faces").expect("the body's faces") as u32;
                        let shown = (0..faces.max(6)).find_map(|face| crate::scenario::handle_at(&format!("body_gizmo:face:{face}")));
                        (shown.expect("a face to click"), 0.0)
                    }
                };
                assert!(outer.contains(target), "{case}: {target:?} in {outer:?}");
                let at = target + vec2(0.0, -reach);
                h.step(&json!({"click": [at.x, at.y]})).unwrap();
                h.settle();
                assert!(h.app.cam.back().dist(home) > 0.1, "{case}: a click on it turns the view");
                let button = crate::scenario::rect_of("axis_view:home").expect("Home button");
                assert!(outer.contains_rect(button), "{case}: {button:?} in {outer:?}");
                h.step(&json!({"click": [button.center().x, button.center().y]})).unwrap();
                h.settle();
                assert!(h.app.cam.back().dist(home) < 1e-6, "{case}: Home goes back");
            }
        }
    }
}

/// #38988: a window made small steps a large navigator down instead of hiding it, as long as the
/// Normal one shows, and the chosen size comes back with the room.
#[test]
fn a_large_navigator_shrinks_with_the_window_and_comes_back() {
    use crate::prefs::NavigatorSize;

    let side = |h: &mut Harness, width: f32, height: f32, size: NavigatorSize| {
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.call("ui.prefs", json!({"navigator_size": size}));
        h.frames(6);
        h.app.viewport.layout.as_ref().map(|layout| layout.axis_view).filter(|axis| axis.is_positive()).map(|axis| axis.width().round())
    };
    let mut h = Harness::new();
    assert_eq!(side(&mut h, 1280.0, 720.0, NavigatorSize::ExtraLarge), Some(232.0));
    for (width, height) in [(960.0, 600.0), (900.0, 560.0), (800.0, 500.0), (640.0, 480.0), (500.0, 400.0), (320.0, 240.0)] {
        let normal = side(&mut h, width, height, NavigatorSize::Normal);
        for size in [NavigatorSize::Large, NavigatorSize::ExtraLarge] {
            let drawn = side(&mut h, width, height, size);
            assert_eq!(drawn.is_some(), normal.is_some(), "{width}x{height} {size:?}: there wherever Normal is");
            assert!(drawn >= normal, "{width}x{height} {size:?}: {drawn:?}");
            assert_eq!(h.app.preferences.navigator_size, size, "the choice is kept");
        }
    }
    assert_eq!(side(&mut h, 1280.0, 720.0, NavigatorSize::ExtraLarge), Some(232.0));
}

/// #28233: Switching `navigator_position` moves both the signed-axes and custom View Navigator to
/// each corner in the running app without overlapping panels, navigation bar, view angles readout,
/// or viewport status pills, and clicking an axis tip still turns the view.
#[test]
fn navigator_position_moves_both_axes_and_custom_navigator_and_keeps_overlays_clear() {
    use crate::prefs::{NavigatorPosition, NavigatorStyle};

    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.prefs", json!({"look_at_anim": false, "show_view_angles": true}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.settle();
        let body_name = h.app.session.world_state().unwrap().bodies[0].name.clone();
        // Prepare a custom navigator body so Custom style renders the custom body gizmo too.
        h.app.run("view.navigator", json!({"body": body_name, "arrows": true, "home": true})).unwrap();
        h.settle();

        for style in [NavigatorStyle::Axes, NavigatorStyle::Custom] {
            let style_id = match style {
                NavigatorStyle::Axes => "axes",
                NavigatorStyle::Custom => "custom",
            };
            h.call("ui.prefs", json!({"navigator_style": style_id}));
            h.settle();

            let mut centers = Vec::new();
            for (pos, id) in [
                (NavigatorPosition::TopLeft, "top_left"),
                (NavigatorPosition::TopRight, "top_right"),
                (NavigatorPosition::BottomLeft, "bottom_left"),
                (NavigatorPosition::BottomRight, "bottom_right"),
            ] {
                h.call("ui.prefs", json!({"navigator_position": id}));
                h.settle();

                let vp = h.app.viewport.rect.expect("viewport rect");
                let layout = h.app.viewport.layout.as_ref().expect("viewport layout");
                let outer = crate::scenario::rect_of("axis_view:outer").expect("navigator outer rect");
                assert!(vp.contains_rect(outer), "{mode:?} {style:?} {pos:?}: {outer:?} inside {vp:?}");
                assert!(!outer.intersect(layout.navigation).is_positive(), "{mode:?} {style:?} {pos:?}: clears nav bar");
                let usable = crate::shell::host_usable(&h.app).unwrap();
                assert!(usable.contains_rect(crate::panel_runtime::logical_rect(outer)), "{mode:?} {style:?} {pos:?}: clears panels");

                let readout = crate::scenario::rect_of("view_angles:readout").expect("view angles readout visible in every corner");
                assert!(vp.contains_rect(readout), "{mode:?} {style:?} {pos:?}: readout inside viewport");
                assert!(!readout.intersect(outer).is_positive(), "{mode:?} {style:?} {pos:?}: readout clears navigator");
                if pos.is_top() {
                    assert!(readout.top() >= outer.bottom(), "{mode:?} {style:?} {pos:?}: readout below top navigator");
                } else {
                    assert!(readout.bottom() <= outer.top(), "{mode:?} {style:?} {pos:?}: readout above bottom navigator");
                }

                if style == NavigatorStyle::Axes {
                    // Clicking an axis tip in the moved corner still turns the view.
                    h.call("ui.view", json!({"view": "home"}));
                    h.settle();
                    let before = h.app.cam.back();
                    let tip = crate::scenario::handle_at("axis_view:z").expect("Z tip in moved corner");
                    h.step(&json!({"click": [tip.x, tip.y]})).unwrap();
                    h.settle();
                    assert!(h.app.cam.back().dist(before) > 0.1, "{mode:?} {pos:?}: clicking Z tip turns view");
                }

                centers.push(outer.center());
            }
            // TopLeft is left of TopRight, BottomLeft is left of BottomRight,
            // Top* are above Bottom*.
            assert!(centers[0].x < centers[1].x, "{mode:?} {style:?}: top_left left of top_right");
            assert!(centers[2].x < centers[3].x, "{mode:?} {style:?}: bottom_left left of bottom_right");
            assert!(centers[0].y < centers[2].y, "{mode:?} {style:?}: top_left above bottom_left");
            assert!(centers[1].y < centers[3].y, "{mode:?} {style:?}: top_right above bottom_right");
        }
    }
}
