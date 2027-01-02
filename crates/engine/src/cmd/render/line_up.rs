//! Lining the render camera up with the product, and the depth a lens focuses by (#45622). The
//! picks and the order of the steps are here; how a line runs in the picture, and the turns that
//! follow from it, are `cad_geom::shot_camera`'s.

use cad_geom::shot_camera::{Across, Depth, PictureAxes, depth_of, line_through, rolled_to, seen_line, square_sight};
use cad_geom::vector::{direction_between, with_sense_of};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::render_settings::RenderSetup;
use solidcraft_viewport::Camera;

use super::typed_reply;
use crate::cmd::{measure_sel, selection, view_navigation};
use crate::params::bad;
use crate::schema::render_camera::{AlignMode, AlignParams, CameraAligned, FocusFound, FocusParams, ReferenceRuns, RenderCamera, SeenReference};
use crate::{Result, Sel, Session};

const NEEDS_FACE: &str = "select a planar face, a cut face of a section or a plane to look squarely at";
const NEEDS_REFERENCE: &str = "select a straight edge, an axis, a round face, two points or a planar face as the reference";
const SEEN_AS_A_POINT: &str = "the reference points straight at the camera, so the picture shows it as a point; select another one";
const NEEDS_POINT: &str = "select a face, an edge, a vertex or a point to focus on";

const NOT_ON_SHAPE: &str = "the picked point was not found on the exact face or edge; select another one";

/// A line in space the picture is lined up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    pub point: Vec3,
    /// A unit vector.
    pub direction: Vec3,
}

/// The camera's own axes and, in perspective, its eye.
fn picture(camera: &Camera) -> (PictureAxes, Option<Vec3>) {
    let (right, up, back) = camera.basis();
    (PictureAxes { right, up, back }, (camera.fov > 0.0).then(|| camera.eye()))
}

fn line_of(s: &Session, pick: &Sel) -> Option<Reference> {
    let (point, direction) = match pick {
        Sel::Edge { body, index, .. } => solidcraft_kernel::datum::edge_line(&s.world_state().ok()?.body(body)?.body, *index).ok()?,
        // A cylinder, cone or torus stands for its axis.
        Sel::Face { body, index, .. } => {
            let state = s.world_state().ok()?;
            solidcraft_kernel::datum::surface_axis(measure_sel::face_surface_of(state.body(body)?, *index)?).ok()?
        }
        Sel::Axis { name, feature: None } => s.origin_axis(name).or_else(|| measure_sel::axis_named(s, name, None))?,
        Sel::Axis { name, feature } => measure_sel::axis_named(s, name, *feature)?,
        _ => return None,
    };
    // Where it was picked rather than where its line happens to start, which may be out of sight.
    let point = match pick {
        Sel::Edge { .. } => focus_point(s, pick).ok().flatten().unwrap_or(point),
        _ => point,
    };
    Some(Reference { point, direction })
}

/// A picked point, and no other item: a face or an edge has points, but is none.
fn point_of(s: &Session, pick: &Sel) -> Option<Vec3> {
    let is_point = matches!(
        pick,
        Sel::Vertex { .. }
            | Sel::CutVertex { .. }
            | Sel::ConstructionPoint { .. }
            | Sel::SketchPoint { .. }
            | Sel::ExternalSketchPoint { .. }
            | Sel::PlacedSketchPoint { .. }
            | Sel::PointCloudPoint { .. }
            | Sel::JointOrigin { .. }
    );
    is_point.then(|| selection::anchor_of(s, pick)).flatten()
}

/// The point and normal of a flat pick. Edges have planes too, but here they are lines.
fn flat_of(s: &Session, pick: &Sel) -> Option<Reference> {
    matches!(pick, Sel::Face { .. } | Sel::CutFace { .. } | Sel::Plane { .. } | Sel::Profile { .. })
        .then(|| view_navigation::pick_target(s, pick))
        .flatten()
        .map(|(point, direction)| Reference { point, direction })
}

/// Whether the camera can look squarely at `pick`.
pub fn faces(s: &Session, pick: &Sel) -> bool {
    flat_of(s, pick).is_some()
}

/// The reference among `picks`: the first straight edge, axis or round face's axis, else the line through the first
/// two points, else the first planar face's normal.
pub fn reference(s: &Session, picks: &[Sel]) -> Option<Reference> {
    if let Some(line) = picks.iter().find_map(|pick| line_of(s, pick)) {
        return Some(line);
    }
    let mut points = picks.iter().filter_map(|pick| point_of(s, pick));
    if let (Some(a), Some(b)) = (points.next(), points.next())
        && let Some(direction) = direction_between(a.into(), b.into())
    {
        return Some(Reference { point: a, direction: direction.into() });
    }
    picks.iter().find_map(|pick| flat_of(s, pick))
}

/// Which way `reference` runs in the picture of `camera`, right and up, or `None` where the
/// picture shows it as a point.
pub fn seen(camera: &Camera, reference: &Reference) -> Option<[f64; 2]> {
    let (axes, eye) = picture(camera);
    seen_line(&axes, eye, reference.point, reference.direction)
}

fn with_axes(camera: &Camera, axes: &PictureAxes) -> Option<Camera> {
    camera.with_frame(axes.right, axes.back)
}

fn picks(s: &Session, items: Option<crate::schema::delete::SelectionItems>) -> Result<Vec<Sel>> {
    match items {
        Some(items) => Ok(items.0),
        None => s.selected_items(),
    }
}

pub(super) fn align(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.camera.align";
    let input: AlignParams = crate::schema::check::read(cmd, params)?;
    let picks = picks(s, input.items)?;
    let camera = s.effective_render_camera().unwrap_or_default();
    let turned = || bad(cmd, "the camera cannot be turned that way");
    let (to, reference) = match input.mode {
        AlignMode::Face => {
            let faced = picks.iter().position(|pick| flat_of(s, pick).is_some()).ok_or_else(|| bad(cmd, NEEDS_FACE))?;
            let face = picks.get(faced).ok_or_else(|| bad(cmd, NEEDS_FACE))?;
            let Reference { point, direction } = flat_of(s, face).ok_or_else(|| bad(cmd, NEEDS_FACE))?;
            // A face is seen from outside its body. A plane has no outside: the side in view stays.
            let back = match face {
                Sel::Plane { .. } | Sel::Profile { .. } => with_sense_of(direction.into(), camera.back().into(), 1e-24).map_or(direction, Vec3::from),
                _ => direction,
            };
            let square = Camera { target: point, ..camera.looking_from(back) };
            let rest: Vec<Sel> = picks.iter().enumerate().filter(|(at, _)| *at != faced).map(|(_, pick)| pick.clone()).collect();
            if rest.is_empty() {
                (square, None)
            } else {
                let reference = reference(s, &rest).ok_or_else(|| bad(cmd, NEEDS_REFERENCE))?;
                let seen = seen(&square, &reference).ok_or_else(|| bad(cmd, SEEN_AS_A_POINT))?;
                let axes = rolled_to(&picture(&square).0, seen, input.across.into(), input.flip);
                (with_axes(&square, &axes).ok_or_else(turned)?, Some(reference))
            }
        }
        AlignMode::Level => {
            let reference = reference(s, &picks).ok_or_else(|| bad(cmd, NEEDS_REFERENCE))?;
            let seen = seen(&camera, &reference).ok_or_else(|| bad(cmd, SEEN_AS_A_POINT))?;
            let axes = rolled_to(&picture(&camera).0, seen, input.across.into(), input.flip);
            (with_axes(&camera, &axes).ok_or_else(turned)?, Some(reference))
        }
        AlignMode::Uprights => {
            let reference = reference(s, &picks).ok_or_else(|| bad(cmd, NEEDS_REFERENCE))?;
            let axes = square_sight(&picture(&camera).0, reference.direction, input.flip).ok_or_else(|| bad(cmd, SEEN_AS_A_POINT))?;
            (with_axes(&camera, &axes).ok_or_else(turned)?, Some(reference))
        }
    };
    // The same bounds as a camera given or saved.
    RenderSetup { camera: to, ..Default::default() }.validate().map_err(|e| bad(cmd, e.to_string()))?;
    s.camera = Some(to);
    s.render_camera = Some(to);
    let reference = reference.map(|r| SeenReference { point: r.point.into(), direction: r.direction.into(), in_picture: seen(&to, &r) });
    typed_reply(cmd, CameraAligned { camera: RenderCamera(to), reference, document_changed: false, param_warnings: Vec::new() })
}

/// The exact point a pick focuses on, `None` for a pick with no point. A click on a curved face or
/// edge lands on its drawn approximation, so it is taken to the surface or curve itself, and one
/// that can't be is refused. A mesh body's faces are its exact shape.
///
/// # Errors
/// Why a picked face or edge gave no point of its own.
pub fn focus_point(s: &Session, pick: &Sel) -> std::result::Result<Option<Vec3>, String> {
    let (Sel::Edge { body: name, .. } | Sel::Face { body: name, .. }) = pick else { return Ok(selection::anchor_of(s, pick)) };
    let state = s.world_state().map_err(|e| e.to_string())?;
    let body = &state.body(name).ok_or_else(|| format!("no body `{name}`"))?.body;
    let Some(clicked) = selection::anchor_of(s, pick) else { return Ok(None) };
    if body.is_mesh() {
        return Ok(Some(clicked));
    }
    let exact = match pick {
        Sel::Edge { index, .. } => solidcraft_kernel::edge_closest_point(body, *index, clicked),
        Sel::Face { index, .. } => solidcraft_kernel::point_closest(clicked, body, solidcraft_kernel::Members::Faces(std::slice::from_ref(index)))
            .map(|found| found.map(|found| found.to)),
        _ => Ok(None),
    };
    exact.map_err(|e| format!("{NOT_ON_SHAPE}: {e}"))?.ok_or_else(|| NOT_ON_SHAPE.into()).map(Some)
}

/// How deep `point` lies for `camera`.
fn depth(camera: &Camera, point: Vec3) -> Depth {
    depth_of(camera.eye(), camera.back(), point)
}

/// The ends of a line that shows `reference` in the picture of `camera`: from a point on it, a
/// quarter of the picture's height to either side when it is seen from the side.
pub fn reference_ends(camera: &Camera, reference: &Reference) -> [Vec3; 2] {
    line_through(reference.point, reference.direction, camera.half_height_at(reference.point))
}

/// The corners, in order, of what the focus plane of `camera` at `focus_mm` cuts out of `bounds`:
/// empty where it misses them.
pub fn focus_plane(camera: &Camera, focus_mm: f64, bounds: &solidcraft_geom::Aabb3) -> Vec<Vec3> {
    if bounds.is_empty() || camera.fov <= 0.0 {
        return Vec::new();
    }
    cad_geom::shot_camera::focus_outline(&picture(camera).0, camera.eye(), focus_mm, bounds.min, bounds.max)
}

pub(super) fn focus(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.camera.focus";
    let input: FocusParams = crate::schema::check::read(cmd, params)?;
    let camera = s.effective_render_camera().unwrap_or_default();
    if camera.fov <= 0.0 {
        return Err(bad(cmd, "an orthographic camera has no focus; choose a perspective one"));
    }
    let point = match input.point {
        Some(point) => point.0,
        None => picks(s, input.items)?
            .iter()
            .rev()
            .find_map(|pick| focus_point(s, pick).transpose())
            .ok_or_else(|| bad(cmd, NEEDS_POINT))?
            .map_err(|why| bad(cmd, why))?,
    };
    let depth = depth(&camera, point);
    // The nearest and farthest a lens may focus (`ThinLens::validate`).
    if !(1e-6..=1e9).contains(&depth.axial) {
        return Err(bad(cmd, "the point is behind the camera or level with it; select one in front of it"));
    }
    typed_reply(
        cmd,
        FocusFound {
            point: point.into(),
            focus_distance_mm: depth.axial,
            lateral_mm: depth.lateral,
            slant_mm: depth.slant,
            document_changed: false,
            param_warnings: Vec::new(),
        },
    )
}

impl From<ReferenceRuns> for Across {
    fn from(runs: ReferenceRuns) -> Self {
        match runs {
            ReferenceRuns::Horizontal => Across::Horizontal,
            ReferenceRuns::Up => Across::Up,
        }
    }
}
