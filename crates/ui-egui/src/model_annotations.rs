//! Model annotations in the view (RFC 0025, S1b): the datum features and feature control frames of
//! each shown annotation plane, drawn on the model with the drawing's own GD&T strokes (#7362's
//! geometry, as a drawing sheet draws them), at a constant size on screen, so they read at any zoom.
//!
//! - A frame's corner and a datum's box stand at their place on their plane; the box faces the
//!   screen. A leader runs to what they control: a dot on a face, an arrowhead on an edge, the
//!   filled datum triangle for a datum. A frame on a size dimension points at the feature the
//!   dimension sizes (a hole's centre).
//! - A lost reference is drawn at its last good place in the warning colour, with a ✕ (D26: shape,
//!   never colour alone), and is never moved to other geometry.
//! - A hidden plane draws nothing. Annotations stay out of the way while a sketch is edited, as
//!   notes do.
//!
//! Where everything stands is worked out when the design or the model changes, not every frame.

use std::cell::RefCell;
use std::sync::Arc;

use egui::{Pos2, Rect, Stroke, pos2, vec2};
use solidcraft_engine::doc::annotations::{AnnotationPlane, ModelControls};
use solidcraft_engine::doc::drawing::dimension::Status;
use solidcraft_engine::drawing_scene;
use solidcraft_engine::geom::gdt::{self, Style};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::record::{Vec2, Vec3};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// Screen points per millimetre of an annotation's paper drawing: a 3.5 mm text height reads at
/// about the size of the view's small text.
const PIXELS_PER_MM: f32 = 3.4;

/// What an annotation is, for its leader's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Frame,
    Datum,
}

/// One annotation as the view draws it.
#[derive(Clone)]
pub(crate) struct Placed {
    pub(crate) id: u64,
    pub(crate) kind: Kind,
    layout: gdt::Layout,
    /// Its place on its plane, in the design's frame: a frame's lower-left corner, a datum box's
    /// lower middle.
    at: Vec3,
    /// Where its leader ends on the model, when it has one.
    end: Option<Vec3>,
    /// Its reference is lost (or its plane is).
    pub(crate) lost: bool,
    /// The component its plane belongs to: the component's Annotations folder eye hides it.
    component: u64,
}

thread_local! {
    /// Each shown plane's plane as last worked out, by the same key as [`PLACED`].
    static PLANES: RefCell<Option<(usize, usize, Arc<Vec<(u64, solidcraft_kernel::api::record::Plane)>>)>> = const { RefCell::new(None) };
    /// The annotations as last worked out, for the design and model state they were worked out
    /// from (by identity).
    static PLACED: RefCell<Option<(usize, usize, Arc<Vec<Placed>>)>> = const { RefCell::new(None) };
}

/// Every shown annotation, worked out again only when the design or the model changed.
pub(crate) fn placed(app: &SolveApp) -> Arc<Vec<Placed>> {
    let doc = &app.session.doc;
    if doc.annotations.planes.is_empty() {
        return Arc::new(Vec::new());
    }
    let state = app.session.model.state();
    let key = (Arc::as_ptr(doc) as usize, Arc::as_ptr(&state) as usize);
    if let Some(hit) = PLACED.with(|c| c.borrow().as_ref().filter(|(d, s, _)| (*d, *s) == key).map(|(_, _, p)| p.clone())) {
        return hit;
    }
    let vals = doc.param_values().0;
    let mut out = Vec::new();
    let mut frames = Vec::new();
    for plane in doc.annotations.planes.iter().filter(|p| !p.hidden) {
        let Ok(frame) = doc.annotation_plane_frame(&vals, &state, plane) else { continue };
        frames.push((plane.id, frame));
        let plane_lost = !matches!(doc.annotation_plane_status(&app.session.model, plane), Status::Ok);
        let standard = doc.annotations.standard_in_use(plane.component, &doc.units);
        let mut add = |id: u64, kind: Kind, layout: gdt::Result<gdt::Layout>, at: [f64; 2], controls: &ModelControls| {
            let Ok(layout) = layout else { return };
            let (status, end) = doc.resolve_model_controls(&app.session.model, plane, controls);
            let lost = plane_lost || !matches!(status, Status::Ok);
            // A frame on a size dimension points at the feature it sizes: the centre of the
            // projected circle (a hole's axis), or the dimension's first point.
            let end = match controls {
                ModelControls::Dimension { constraint } => plane
                    .sketch
                    .constraints
                    .iter()
                    .find(|c| c.id == *constraint)
                    .and_then(|c| plane.sketch.constraint_points(&c.kind).first().and_then(|i| plane.sketch.point(*i)))
                    .map(|p| frame.to_world(p)),
                _ => leader_end(plane, controls, end),
            };
            out.push(Placed { id, kind, layout, at: frame.to_world(Vec2::new(at[0], at[1])), end, lost, component: plane.component });
        };
        for datum in &plane.datums {
            let identifier = gdt::DatumIdentifier { standard, letters: datum.letters.clone() };
            add(datum.id, Kind::Datum, identifier.layout(Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM }), datum.at, &datum.controls);
        }
        for f in &plane.frames {
            add(f.id, Kind::Frame, drawing_scene::gdt::frame_items(&f.frame(standard)), f.at, &f.controls);
        }
    }
    let out = Arc::new(out);
    PLACED.with(|c| *c.borrow_mut() = Some((key.0, key.1, out.clone())));
    PLANES.with(|c| *c.borrow_mut() = Some((key.0, key.1, Arc::new(frames))));
    out
}

/// Each shown annotation plane's plane, worked out with [`placed`].
fn plane_frames(app: &SolveApp) -> Arc<Vec<(u64, solidcraft_kernel::api::record::Plane)>> {
    let _ = placed(app);
    let state = app.session.model.state();
    let key = (Arc::as_ptr(&app.session.doc) as usize, Arc::as_ptr(&state) as usize);
    PLANES.with(|c| c.borrow().as_ref().filter(|(d, s, _)| (*d, *s) == key).map(|(_, _, p)| p.clone())).unwrap_or_default()
}

/// Where a leader ends: the face's picked point or the point along the edge.
fn leader_end(_plane: &AnnotationPlane, controls: &ModelControls, found: Option<Vec3>) -> Option<Vec3> {
    match controls {
        ModelControls::Face { at, .. } => Some(found.unwrap_or(*at)),
        ModelControls::Edge { .. } => found,
        ModelControls::Dimension { .. } => None,
    }
}

/// Where `p`'s box stands on screen, when its place is in front of the camera.
pub(crate) fn screen_rect(p: &Placed, proj: &Proj) -> Option<Rect> {
    let at = proj.to_screen(p.at)?;
    let size = vec2(p.layout.size_mm.x as f32, p.layout.size_mm.y as f32) * PIXELS_PER_MM;
    let min = match p.kind {
        Kind::Frame => pos2(at.x, at.y - size.y),
        Kind::Datum => pos2(at.x - size.x / 2.0, at.y - size.y),
    };
    Some(Rect::from_min_size(min, size))
}

/// Draws the shown annotations over the model.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.session.doc.annotations.planes.is_empty() || crate::sketch_view::active_sketch(app).is_some() {
        return;
    }
    let t = Tokens::get();
    for p in placed(app).iter().filter(|p| !app.session.folder_hidden(&folder_key(p.component))) {
        let Some(rect) = screen_rect(p, proj) else { continue };
        let ink = if p.lost { t.warning } else { t.text };
        if let Some(end) = p.end.and_then(|e| proj.to_screen(e)) {
            leader(painter, rect, end, p.kind, ink);
        }
        painter.rect_filled(rect.expand(3.0), 2.0, t.panel);
        crate::drawing_workspace::gdt::paint_layout(painter, rect, &p.layout, ink);
        if p.lost {
            // ✕ by the box's top-right corner: a lost reference, kept where it was last found.
            let c = rect.right_top() + vec2(8.0, -2.0);
            let r = 4.0;
            let stroke = Stroke::new(1.8, t.warning);
            painter.line_segment([c + vec2(-r, -r), c + vec2(r, r)], stroke);
            painter.line_segment([c + vec2(-r, r), c + vec2(r, -r)], stroke);
        }
    }
}

/// A leader from the box's nearest side to `end`, finished as the standards finish one: a frame's
/// arrowhead, a datum's filled triangle.
fn leader(painter: &egui::Painter, rect: Rect, end: Pos2, kind: Kind, ink: egui::Color32) {
    if rect.expand(4.0).contains(end) {
        return;
    }
    let start = pos2(
        end.x.clamp(rect.left(), rect.right()),
        if end.y > rect.bottom() {
            rect.bottom()
        } else if end.y < rect.top() {
            rect.top()
        } else {
            rect.center().y
        },
    );
    let start = if end.x > rect.right() && end.y >= rect.top() && end.y <= rect.bottom() { pos2(rect.right(), rect.center().y) } else { start };
    let start = if end.x < rect.left() && end.y >= rect.top() && end.y <= rect.bottom() { pos2(rect.left(), rect.center().y) } else { start };
    painter.line_segment([start, end], Stroke::new(1.2, ink));
    let along = end - start;
    let len = along.length();
    if len < 1.0 {
        return;
    }
    let dir = along / len;
    let side = vec2(-dir.y, dir.x);
    let (length, half) = match kind {
        Kind::Frame => (10.0, 3.0),
        Kind::Datum => (7.0, 6.0),
    };
    let base = end - dir * length;
    painter.add(egui::Shape::convex_polygon(vec![end, base + side * half, base - side * half], ink, Stroke::NONE));
}

/// The Browser key of component `component`'s Annotations folder.
pub(crate) fn folder_key(component: u64) -> String {
    format!("c{component}/annotations")
}

/// The Annotations folder of component `component` in the Browser, beside its Joints (RFC 0025,
/// §5.2): shown only when the component has an annotation plane. Each plane is a row with its eye;
/// under it, its datum features and feature control frames, each marked when what it references is
/// lost. The folder's eye hides them all.
pub(crate) fn browser_rows(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, component: u64, depth: usize) {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    let planes: Vec<AnnotationPlane> = app.session.doc.annotations.planes.iter().filter(|p| p.component == component).cloned().collect();
    if planes.is_empty() || app.tree.search.on() {
        return;
    }
    let key = folder_key(component);
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, &key, start_open);
    let folder_shown = !app.session.folder_hidden(&key);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(folder_shown), icon: "folder", label: "Annotations", dim: !folder_shown, ..Default::default() },
    );
    if r.eye {
        crate::browser::toggle_folder(app, &key);
    } else if r.fold || r.clicked {
        toggle(app, &key, start_open);
    }
    if !open {
        return;
    }
    let placed = placed(app);
    let lost = |id: u64| placed.iter().any(|p| p.id == id && p.lost);
    let standard = app.session.doc.annotations.standard_in_use(component, &app.session.doc.units);
    for plane in planes {
        let plane_key = format!("annotation_plane:{}", plane.id);
        let plane_open = is_open(app, &plane_key, true);
        let has_children = !plane.datums.is_empty() || !plane.frames.is_empty();
        let r = node_row(
            rows,
            Spec { key: &plane_key, ..Default::default() },
            Row {
                depth: depth + 1,
                fold: has_children.then_some(plane_open),
                eye: Some(!plane.hidden),
                icon: "plane",
                label: &plane.name,
                name: true,
                dim: plane.hidden || !folder_shown,
                ..Default::default()
            },
        );
        if r.eye {
            let _ = app.run("annotation.plane.edit", serde_json::json!({"plane": plane.id, "set": {"hidden": !plane.hidden}}));
        } else if r.fold || (r.clicked && has_children) {
            toggle(app, &plane_key, true);
        }
        if !plane_open {
            continue;
        }
        let children = plane
            .datums
            .iter()
            .map(|d| (d.id, "drawing_datum", format!("[{}]", d.letters)))
            .chain(plane.frames.iter().map(|f| (f.id, "drawing_gdt", frame_label(f, standard))));
        for (id, icon, label) in children {
            let child_key = format!("annotation:{id}");
            let warn = lost(id);
            node_row(
                rows,
                Spec { key: &child_key, ..Default::default() },
                Row {
                    depth: depth + 2,
                    icon,
                    label: &label,
                    name: true,
                    dim: plane.hidden || !folder_shown,
                    status: warn.then_some(crate::ui_kit::Status::Warning),
                    ..Default::default()
                },
            );
        }
    }
}

/// A frame's row: its characteristic's name, then its tolerance and datums as the frame reads
/// them, with the circled modifiers written out, since the Browser's text has no such glyphs.
fn frame_label(f: &solidcraft_engine::doc::annotations::ModelFrame, standard: gdt::Standard) -> String {
    let cells = f.frame(standard).compartments().unwrap_or_default();
    let rest = cells.get(1..).unwrap_or_default().join(" | ").replace('Ⓜ', " (M)").replace('Ⓛ', " (L)").replace('Ⓟ', " (P)");
    format!("{} {rest}", crate::drawing_workspace::gdt::name(f.characteristic))
}

/// The dimensions of every shown annotation plane (RFC 0025: they are sketch dimensions), drawn as
/// a finished sketch's shown dimensions are, on the plane where the model has it now. The
/// component's Annotations folder eye and each plane's own eye hide them.
pub(crate) fn draw_dims(app: &SolveApp, painter: &egui::Painter, proj: &Proj, drawn: &mut Vec<crate::dim_view::ModelDim>) {
    if crate::sketch_view::active_sketch(app).is_some() {
        return;
    }
    for (id, plane) in plane_frames(app).iter() {
        let Some(p) = app.session.doc.annotations.plane(*id) else { continue };
        if app.session.folder_hidden(&folder_key(p.component)) || p.sketch.constraints.is_empty() {
            continue;
        }
        crate::browser::sketch_dims(app, painter, proj, *id, &p.sketch, plane, &[], true, drawn);
    }
}
