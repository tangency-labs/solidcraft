//! A labelled navigator in the design's Front/Top frame. The bevels are real click
//! targets. Project once so the paint, hover, click and control handles always agree.
use super::*;
use cad_geom::vector;
use solidcraft_viewport::StandardView;

// Leave space for the surrounding orbit, roll and Home controls at any angle.
const HALF: f32 = 40.0;
const INSET: f64 = 0.76;

struct Facet {
    points: Vec<Pos2>,
    center: Pos2,
    direction: Vec3,
    key: String,
    face: Option<(StandardView, &'static str)>,
}

fn on_inner_side(p: Pos2, a: Pos2, b: Pos2) -> bool {
    let point = |v: Pos2| Vec2::new(f64::from(v.x), f64::from(v.y));
    cad_geom::polyline::segment_side(point(p), point(a), point(b)) > 0.0
}

impl Facet {
    // All polygons are convex, in clockwise screen order.
    fn contains(&self, p: Pos2) -> bool {
        self.points.iter().zip(self.points.iter().cycle().skip(1)).all(|(&a, &b)| on_inner_side(p, a, b))
    }

    fn paint(&self, painter: &egui::Painter, t: &Tokens, scale: f32, hovered: bool) {
        let shade = 0.14 + vector::dot(self.direction.into(), [0.10, 0.04, -0.12]);
        let fill = if hovered { t.navigator_hover } else { t.navigator_face.lerp_to_gamma(t.navigator_border, shade.clamp(0.0, 0.34) as f32) };
        let stroke = if hovered { Stroke::new(1.6, t.accent) } else { Stroke::new(0.9, t.navigator_border) };
        painter.add(Shape::convex_polygon(self.points.clone(), fill, stroke));
        let Some((_, label)) = self.face else { return };
        // Keep words upright, including when the view is rolled. A nearly edge-on
        // face keeps its click target but never prints across a neighbouring face.
        for size in [14.0, 12.0, 10.0] {
            let font = FontId::proportional(size * scale);
            let text = painter.layout_no_wrap(label.to_owned(), font, t.navigator_text);
            let r = Rect::from_center_size(self.center, text.size());
            if [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].iter().all(|&p| self.contains(p)) {
                painter.galley(r.min, text, t.navigator_text);
                break;
            }
        }
    }
}

fn visible(cam: &Camera, center: Pos2, scale: f32) -> Vec<Facet> {
    let (r, u, b) = cam.basis();
    let axes = crate::view_compass::ViewAxes { right: cam.to_frame(r).into(), up: cam.to_frame(u).into(), back: cam.to_frame(b).into() };
    let project = |p: Vec3| {
        let ([x, y], _) = axes.pose(p.into());
        center + vec2(x as f32, y as f32) * (HALF * scale)
    };
    let mut facets = Vec::with_capacity(13);
    let mut add = |direction: Vec3, corners: &[Vec3], key: String, face| {
        // Standard top and bottom stop just short of the pole.
        if axes.pose(direction.into()).1 <= 1e-5 {
            return;
        }
        let mut points: Vec<_> = corners.iter().copied().map(project).collect();
        let middle = project(corners.iter().copied().fold(Vec3::ZERO, |a, p| a + p) / corners.len() as f64);
        if !on_inner_side(middle, points[0], points[1]) {
            points.reverse();
        }
        facets.push(Facet { points, center: middle, direction, key, face });
    };
    let sides = [
        (-Vec3::Y, "front", StandardView::Front, tr!("view_cube.front")),
        (Vec3::Y, "back", StandardView::Back, tr!("view_cube.back")),
        (Vec3::X, "right", StandardView::Right, tr!("view_cube.right")),
        (-Vec3::X, "left", StandardView::Left, tr!("view_cube.left")),
        (Vec3::Z, "top", StandardView::Top, tr!("view_cube.top")),
        (-Vec3::Z, "bottom", StandardView::Bottom, tr!("view_cube.bottom")),
    ];
    // A vertex has one coordinate on the box and two at the inset. Each
    // orthogonal pair makes a rectangular bevel, each triple a triangular corner.
    for (i, &(n, name, view, label)) in sides.iter().enumerate() {
        let x = if n.x == 0.0 { Vec3::X } else { Vec3::Y } * INSET;
        let y = Vec3::from(vector::cross(n.into(), x.into()));
        add(n, &[n - x - y, n + x - y, n + x + y, n - x + y], format!("view_cube:{name}"), Some((view, label)));
        for (j, &(m, other, ..)) in sides.iter().enumerate().skip(i + 1) {
            if n == -m {
                continue;
            }
            let a = n + m * INSET;
            let b = m + n * INSET;
            let span = Vec3::from(vector::cross(n.into(), m.into())) * INSET;
            add(n + m, &[a - span, b - span, b + span, a + span], format!("view_cube:edge:{name}:{other}"), None);
            for &(k, last, ..) in &sides[j + 1..] {
                if k != -n && k != -m {
                    add(n + m + k, &[a + k * INSET, b + k * INSET, k + (n + m) * INSET], format!("view_cube:corner:{name}:{other}:{last}"), None);
                }
            }
        }
    }
    facets
}

fn snap(app: &mut SolveApp, facet: &Facet) {
    let pivot = navigator_controls::custom_pivot(app);
    let Some((view, _)) = facet.face else {
        navigator_controls::navigate(app, None, Some(facet.direction), None, pivot);
        return;
    };
    // A named face must give the same upright view as its keyboard shortcut,
    // even if the previous view was rolled or looking straight down.
    let from = app.cam_anim.map_or(app.cam, |a| a.end());
    let mut to = from;
    to.set_view(view);
    let mut to = crate::view_angles::keep_locked(app, app.cam, to);
    if app.preferences.navigation.navigator_fit {
        app.animate_to_fitted(to);
    } else {
        if let Some(p) = pivot {
            to.place(p, from.frame_coords(p));
        }
        app.animate_to(to);
    }
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, focused_view: bool) {
    let outer = axis_rect(app, rect);
    if !outer.is_positive() || !outer.is_finite() {
        app.viewport.axis_drag = None;
        app.viewport.axis_warp = None;
        crate::scenario::publish_count("axis_view_highlights", 0.0);
        return;
    }
    crate::scenario::publish_rect("axis_view:outer", outer);
    let scale = outer.width() / navigator_controls::DESIGN_SIZE;
    let c = outer.center();
    let orbiting = axis_view_orbit(app, ui, rect, true);
    let dragging = ui.ctx().dragged_id().is_some() || ui.ctx().drag_stopped_id().is_some();
    let active = app.viewport.axis_drag.is_some() || (!dragging && ui.rect_contains_pointer(outer));
    let pointer = (!orbiting && !dragging && ui.is_enabled() && ui.rect_contains_pointer(outer))
        .then(|| ui.input(|i| i.pointer.interact_pos()))
        .flatten()
        .filter(|p| !crate::shell::covered(app, *p));
    let facets = visible(&app.cam, c, scale);
    let hit = pointer.and_then(|p| facets.iter().position(|f| f.contains(p)));
    let t = Tokens::get();
    let painter = ui.painter_at(outer);
    for (i, f) in facets.iter().enumerate() {
        crate::scenario::publish_handle(&f.key, f.center);
        if hit != Some(i) {
            f.paint(&painter, &t, scale, false);
        }
    }
    crate::scenario::publish_count("navigator:active", f64::from(u8::from(active)));
    crate::scenario::publish_count("axis_view_highlights", f64::from(u8::from(hit.is_some())));
    if let Some(f) = hit.and_then(|i| facets.get(i)) {
        f.paint(&painter, &t, scale, true);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if ui.input(|i| i.pointer.primary_clicked()) {
            snap(app, f);
        }
    }
    if app.preferences.navigation.navigator_arrows {
        navigator_controls::arrows(app, ui, &painter, c, scale, active, t);
    }
    if app.preferences.navigation.navigator_home {
        navigator_controls::home(app, ui, &painter, c, scale, active, t);
    }
    if focused_view && app.preferences.navigation.navigator_turn_around {
        navigator_controls::turn_around(app, ui, &painter, c, scale, active, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::vector;
    use solidcraft_viewport::{UpAxis, ViewFrame};

    #[test]
    fn every_face_edge_and_corner_has_its_own_pickable_region() {
        let frame = ViewFrame::new(Vec3::Z, Vec3::X).unwrap();
        for (up, frame) in [(UpAxis::Z, None), (UpAxis::Y, None), (UpAxis::Z, Some(frame))] {
            let mut keys = std::collections::HashSet::new();
            for opposite in [false, true] {
                let mut cam = Camera { up, frame, roll: 0.36, ..Camera::default() };
                if opposite {
                    cam = cam.looking_from(-cam.back());
                }
                let facets = visible(&cam, pos2(400.0, 120.0), 1.0);
                for f in &facets {
                    assert_eq!(facets.iter().filter(|g| g.contains(f.center)).count(), 1, "{}", f.key);
                    assert!(f.contains(f.center));
                    assert!(f.direction.dot(cam.to_frame(cam.back())) > 0.0);
                    assert!(keys.insert(f.key.clone()));
                }
            }
            // Some bevels are exactly edge-on at the isometric angle. Look
            // from a general direction and its reverse to reach all 26.
            for dir in [Vec3::new(1., 2., 4.), Vec3::new(-1., -2., -4.)] {
                let cam = Camera { up, frame, ..Camera::default() };
                for f in visible(&cam.looking_from(cam.from_frame(dir)), Pos2::ZERO, 1.0) {
                    assert!(f.contains(f.center));
                    keys.insert(f.key);
                }
            }
            assert_eq!(keys.len(), 6 + 12 + 8);
        }
    }

    #[test]
    fn clicking_named_faces_levels_the_camera_without_editing_the_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.app.run("view.navigator", json!({"style":"cube"})).unwrap();
        let design = h.app.session.doc.to_json();
        for name in ["front", "right", "top", "back", "left", "bottom"] {
            h.app.cam.set_view(StandardView::Iso);
            if matches!(name, "back" | "left" | "bottom") {
                h.app.cam = h.app.cam.looking_from(-h.app.cam.back());
            }
            h.app.cam.roll = 0.4;
            h.frames(3);
            let mut expected = h.app.cam;
            expected.set_view(StandardView::parse(name).unwrap());
            let at = crate::scenario::handle_at(&format!("view_cube:{name}")).unwrap();
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert!(h.app.cam.back().dist(expected.back()) < 1e-6, "{name}");
            assert!(h.app.cam.basis().1.dist(expected.basis().1) < 1e-6, "{name}");
        }
        assert_eq!(h.app.session.doc.to_json(), design);
        assert!(!h.app.session.has_selection());
    }
}
