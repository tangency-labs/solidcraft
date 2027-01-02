//! Thicken's thickness that changes evenly between two picked places (#34045): a switch, a pick box
//! for the start point and one for the end point, and the thickness at the end. The window's
//! Thickness is the one at the start.

use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ExprKind;
use solidcraft_engine::doc::{FeatureKind, Mat, SizePlaces, apply_point, sheet_of_places};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::Quantity;

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Kind, ModeDrafts};
use crate::dialogs_surface::{Surf, THICKEN_FACES};
use crate::selection::{CONSTRUCTION_POINTS, EXTERNAL_POINTS, FACES, SNAP_POINTS, SelInput, VERTICES, point_value};
use crate::tool_form::Field;

/// The pick box of the place where the thickness is the window's Thickness.
pub(crate) const START_POINT: &str = "ui.varying_start_point";
/// The pick box of the place where it is the thickness at the end.
pub(crate) const END_POINT: &str = "ui.varying_end_point";

/// The varying thickness an edited feature was opened with.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedThickness {
    /// The thickness at the first place, the feature's own.
    pub first: String,
    /// The two places, where they are shown.
    pub places: [Vec3; 2],
    /// The thickness at the second place.
    pub last: String,
}

/// Where a picked point, or a place on a face, is now in the world.
fn point_of(s: &Session, x: &Sel) -> Option<Vec3> {
    match x {
        Sel::Vertex { point, .. } | Sel::Face { point, .. } => Some(*point),
        Sel::ConstructionPoint { name, feature } => crate::dialogs::point_of_pick(s, name, *feature),
        Sel::ExternalSketchPoint { sketch, id } => crate::dialogs::sketch_point_of_pick(s, *sketch, id),
        _ => None,
    }
}

fn place_input(label: &'static str) -> SelInput {
    let accept = FACES | VERTICES | SNAP_POINTS | CONSTRUCTION_POINTS | EXTERNAL_POINTS;
    SelInput::new(label, accept, false).places().tip("ui.varying_point_tip").follows_control()
}

/// The two pick boxes, filled with the saved `places`; each shows as the place it is, on no body.
pub(crate) fn filled_inputs([start, end]: [Vec3; 2]) -> [SelInput; 2] {
    [(START_POINT, start), (END_POINT, end)].map(|(label, point)| {
        let mut input = place_input(label);
        input.items = vec![Sel::Vertex { body: String::new(), point }];
        input
    })
}

/// The two picked places; `None` while one is missing.
pub(crate) fn places(s: &Session, inputs: &[SelInput]) -> Option<[Vec3; 2]> {
    let at = |label: &str| inputs.iter().find(|i| i.label == label).and_then(|i| i.items.first()).and_then(|x| point_of(s, x));
    Some([at(START_POINT)?, at(END_POINT)?])
}

/// A thickness that varies between two places, as the command takes it.
fn sizes([start, end]: [Vec3; 2], at_start: &str, at_end: &str) -> Value {
    json!({"sizes": [{"at": point_value(start), "size": at_start}, {"at": point_value(end), "size": at_end}]})
}

/// Thicken's `thickness`: one length, or with the switch on (`varies`) one that goes from
/// `thickness` to `end`, where an empty `end` is the same thickness; an error while a place is
/// missing.
///
/// The saved first thickness sent alone makes the command keep one that varies
/// (`timeline.redefine`), whatever turned the switch off. So off goes as the same thickness at both
/// saved places, which the command saves as one thickness everywhere. A text that is no length and
/// isn't the saved one goes as it is, so that the message is about the Thickness.
pub(crate) fn thickness_sent(
    app: &SolveApp,
    thickness: &str,
    varies: bool,
    end: &str,
    saved: Option<&SavedThickness>,
    inputs: &[SelInput],
) -> Result<Value, String> {
    if varies {
        let Some(places) = places(&app.session, inputs) else {
            return Err(app.tr_by_id("ui.varying_needs_points").to_string());
        };
        let sent = sizes(places, thickness, if end.trim().is_empty() { thickness } else { end });
        // Left as it was opened, it goes as the thickness that keeps it exactly as it is saved.
        return Ok(match saved {
            Some(saved) if sizes(saved.places, &saved.first, &saved.last) == sent => json!(saved.first),
            _ => sent,
        });
    }
    let could_be_kept = |saved: &SavedThickness| {
        thickness.trim() == saved.first.trim() || crate::length_input::eval(&app.session.doc, thickness, ExprKind::Length).is_ok()
    };
    Ok(match saved {
        Some(saved) if could_be_kept(saved) => sizes(saved.places, thickness, thickness),
        _ => json!(thickness),
    })
}

/// The varying thickness of the saved Thicken `kind`, its places where they are shown: they are
/// saved in the frame of one of its sheets. `frame`, the feature's component's, stands in where that
/// sheet is not shown.
pub(crate) fn saved_thickness(s: &Session, kind: &FeatureKind, frame: &Mat) -> Option<SavedThickness> {
    let FeatureKind::Thicken { thickness, varying: Some(SizePlaces { at, then }), .. } = kind else { return None };
    let last = then.first()?;
    let shown = sheet_of_places(kind).and_then(|sheet| sheet_frame(s, sheet)).unwrap_or(*frame);
    Some(SavedThickness {
        first: thickness.to_string(),
        places: [apply_point(&shown, at.0), apply_point(&shown, last.at.0)],
        last: last.size.to_string(),
    })
}

/// Where `sheet`'s own frame is shown, as the command places a pick on it: in the active placement
/// where it is the active component's, else in its part's first.
fn sheet_frame(s: &Session, sheet: &str) -> Option<Mat> {
    let frames = s.placed_document().body_frames_with_source(&s.model.state());
    let of_sheet = || frames.iter().filter(|(_, own, ..)| own == sheet);
    let active = of_sheet().find(|(_, _, component, path, _)| *component == s.active_component && s.active_occurrence_path.as_ref() == Some(path));
    active.or_else(|| of_sheet().next()).map(|(.., frame)| *frame)
}

/// Whether the faces of `body` all lie on one plane.
fn flat(s: &Session, body: &str) -> bool {
    let st = crate::open_meshing::session_world(s);
    let Some(b) = st.body(body).filter(|b| b.is_surface()) else { return false };
    let plane = |face: usize| crate::dialogs::planar_face(s, body, face).and_then(|(at, normal)| Plane::from_normal(at, normal));
    let Some(first) = plane(0) else { return false };
    (1..b.body.face_count()).all(|face| plane(face).is_some_and(|other| solidcraft_kernel::planar::same_plane(&first, &other)))
}

/// Whether the thickness can vary over what is picked: flat sheets, and flat faces of solids. The
/// command refuses anything else.
fn offered(s: &Session, inputs: &[SelInput]) -> bool {
    let picked = || inputs.iter().enumerate().filter(|(at, i)| *at == 0 || i.label == THICKEN_FACES).flat_map(|(_, i)| &i.items);
    picked().next().is_some()
        && picked().all(|x| match x {
            Sel::Body { name } => flat(s, name),
            Sel::Feature { id } => {
                let st = crate::open_meshing::session_world(s);
                let mut made = st.bodies.iter().filter(|b| b.feature == *id).peekable();
                made.peek().is_some() && made.all(|b| flat(s, &b.name))
            }
            Sel::Face { body, index, .. } => crate::dialogs::planar_face(s, body, *index).is_some(),
            _ => false,
        })
}

/// Whether the input at `index` is Thicken's Surfaces or Faces with the other of the two filled,
/// while the thickness varies: nothing more is needed there, so the next click is for the points.
pub(crate) fn other_surfaces(kind: &Kind, inputs: &[SelInput], index: usize) -> bool {
    let of_surfaces = |(at, input): (usize, &SelInput)| at == 0 || input.label == THICKEN_FACES;
    matches!(kind, Kind::Surface(Surf::Thicken { varies: true, .. }))
        && inputs.get(index).is_some_and(|input| of_surfaces((index, input)))
        && inputs.iter().enumerate().any(|(at, input)| of_surfaces((at, input)) && !input.items.is_empty())
}

/// The rows, the last of their window so that none in use moves. The switch shows where the
/// thickness can vary, and while it is on. True when Enter was pressed in the thickness at the end.
pub(crate) fn rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    k: &mut Surf,
    inputs: &mut Vec<SelInput>,
    active: &mut usize,
    drafts: &mut ModeDrafts,
) -> bool {
    let Surf::Thicken { thickness, varies, end, .. } = k else { return false };
    if !(*varies || offered(&app.session, inputs)) {
        return false;
    }
    let was = *varies;
    render(
        host,
        [Field::toggle("varies_between", "ui.varies_across_sheet", varies)
            .reveals(&[START_POINT, END_POINT])
            .with_help(tr!("ui.varies_across_sheet_tip"))],
    );
    for label in [START_POINT, END_POINT] {
        drafts.pick_as(inputs, active, label, || place_input(label), *varies);
    }
    if !*varies {
        return false;
    }
    // Turned on, the next click is the start point, or the first of the two that is still empty.
    if !was {
        *active = inputs.iter().position(|i| matches!(i.label, START_POINT | END_POINT) && i.items.is_empty()).unwrap_or(0);
    }
    render(
        host,
        [Field::expr("thickness_at_end", "ui.thickness_at_end", end, thickness)
            .with_quantity(Quantity::Length)
            .with_help(tr!("ui.thickness_at_end_tip"))],
    )
}

/// Start and End at the two places while the open window's thickness varies between them, in the
/// look of a Boundary Surface's curve tags: which is which can be told only on the model.
pub(crate) fn draw_tags(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Surface(Surf::Thicken { varies: true, .. }))) else { return };
    let Some([start, end]) = places(&app.session, &d.inputs) else { return };
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    for (word, handle, at) in [(tr!("ui.varying_start_tag"), "start", start), (tr!("ui.varying_end_tag"), "end", end)] {
        let Some(at) = proj.to_screen(at) else { continue };
        let galley = painter.layout_no_wrap(word.to_string(), font.clone(), t.accent);
        let rect = egui::Rect::from_center_size(at, galley.size() + egui::vec2(t.space_8, t.space_4));
        painter.rect_filled(rect, t.radius_sm, t.glyph_bg);
        painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        painter.galley(rect.center() - galley.size() / 2.0, galley, t.accent);
        crate::scenario::publish_target(&format!("viewport:thickness:{handle}"), rect);
    }
}
