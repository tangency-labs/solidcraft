//! A light placed from a point picked on the model: where its reflection shows, along the
//! surface's normal, or turned towards it. The pick and the normal are the kernel's exact ones,
//! the placement maths is `cad_geom::mirrored_source`'s. Nothing here edits the document: the
//! command and the Render workspace's gesture share it.
use super::{array, vector};
use crate::product_scene;
use crate::schema::render_lights::{Estimate, Geometry, Light, LightPatch, PlaceOperation, Placement};
use crate::{Result, Session};
use cad_geom::mirrored_source::{MirrorPoint, Panel, Stand, Viewer, before_all};
use solidcraft_doc::ModelBody;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

/// A pick whose sight line runs nearer along the surface than this is refused: a hair's breadth of
/// the pointer would throw the light across the scene.
pub const GRAZING_DEGREES: f64 = 5.0;
/// A finish rougher than this spreads a reflection wide enough that its outline is a guess.
const ROUGH: f64 = 0.2;
/// A surface flatter than this (1/mm) is flat: a radius of a kilometre.
const FLAT: f64 = 1e-6;
/// How far off the surface the ray to the light starts, so that it does not meet the point it
/// starts from.
const OFF_SURFACE_MM: f64 = 1e-4;
const NO_TURN: &str = "the light cannot be turned about that axis";

/// A point of the product picked for a light.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    pub body: String,
    pub face: usize,
    /// The point and its normal, on the viewer's side.
    pub at: MirrorPoint,
    /// The unit direction from the point to the viewer.
    pub sight: Vec3,
    /// Why the reflection's outline is an estimate there; empty where it is exact.
    pub estimate: Vec<Estimate>,
}

/// Why a pick places no light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoContact {
    /// The sight line meets no shown body.
    Missed,
    /// The sight line runs along the surface ([`GRAZING_DEGREES`]).
    Grazing,
}

impl std::fmt::Display for NoContact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missed => f.write_str("the sight line meets no shown body"),
            Self::Grazing => write!(f, "the sight line runs along the surface, less than {GRAZING_DEGREES} degrees above it"),
        }
    }
}

/// The bodies of the picture a light can be placed on, or stand behind.
fn shown(s: &Session, bodies: &[ModelBody]) -> Vec<usize> {
    (bodies.iter().enumerate()).filter(|(_, b)| s.body_visible(&b.name) && s.doc.model_body_opacity(b) > 0.0).map(|(index, _)| index).collect()
}

/// What the sight line from `origin` along `direction` meets first.
///
/// # Errors
/// For a model that is not settled, and for a body the kernel could not test.
pub fn contact(s: &Session, origin: Vec3, direction: Vec3) -> Result<std::result::Result<Contact, NoContact>> {
    product_scene::settled(s)?;
    let Ok(direction) = solidcraft_viewport::surface::unit_direction(direction) else { return Ok(Err(NoContact::Missed)) };
    let world = s.world_state()?;
    let shown: Vec<&ModelBody> = shown(s, &world.bodies).into_iter().filter_map(|index| world.bodies.get(index)).collect();
    let bodies: Vec<&solidcraft_kernel::Body> = shown.iter().map(|b| &b.body).collect();
    let mut nearest: Option<(&ModelBody, solidcraft_kernel::RayPick)> = None;
    for answer in solidcraft_kernel::fire_rays_at(&bodies, &[(origin, direction)], true).into_iter().flatten() {
        let (Some(body), hit) = (shown.get(answer.body), answer.hit?) else { continue };
        if nearest.as_ref().is_none_or(|(_, near)| hit.depth < near.depth) {
            nearest = Some((body, hit));
        }
    }
    let Some((body, hit)) = nearest else { return Ok(Err(NoContact::Missed)) };
    let sight = -direction;
    let Some(at) = MirrorPoint::new(hit.point, hit.normal).map(|at| at.on_the_side_of(sight)) else {
        return Ok(Err(NoContact::Missed));
    };
    if at.elevation(sight) < GRAZING_DEGREES.to_radians() {
        return Ok(Err(NoContact::Grazing));
    }
    let mut estimate = Vec::new();
    // Without an answer (a mesh body, a pole) the surface is not known to be flat.
    let flat = body.body.face_principal_curvatures_at(hit.face, hit.point)?.is_some_and(|k| k.iter().all(|k| k.abs() <= FLAT));
    if !flat {
        estimate.push(Estimate::Curved);
    }
    if product_scene::finish(s, body, hit.face)?.is_none_or(|finish| finish.roughness() > ROUGH) {
        estimate.push(Estimate::Rough);
    }
    Ok(Ok(Contact { body: body.name.clone(), face: hit.face, at, sight, estimate }))
}

/// The rectangle of an area light.
pub fn panel(light: &Light) -> Option<Panel> {
    match light.geometry {
        Geometry::Area { position_mm, edge_u_mm, edge_v_mm } => {
            Some(Panel { centre: vector(position_mm), sides: [vector(edge_u_mm), vector(edge_v_mm)] })
        }
        _ => None,
    }
}

/// Where `light` stands. `None` for a light that is only a direction.
pub fn source(light: &Light) -> Option<Vec3> {
    match light.geometry {
        Geometry::Directional { .. } => None,
        Geometry::Point { position_mm, .. } | Geometry::Spot { position_mm, .. } | Geometry::Area { position_mm, .. } => Some(vector(position_mm)),
    }
}

/// Where `light` shines from, also for one that is only a direction.
pub fn shines_from(light: &Light) -> Viewer {
    match light.geometry {
        Geometry::Directional { direction, .. } => Viewer::Toward(vector(direction)),
        Geometry::Point { position_mm, .. } | Geometry::Spot { position_mm, .. } | Geometry::Area { position_mm, .. } => {
            Viewer::At(vector(position_mm))
        }
    }
}

/// How an area light lies and how large it is; what is not given stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub roll: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// The edit that moves `light` to `centre`, facing along the unit direction `axis`.
fn faced(light: &Light, centre: Vec3, axis: Vec3, shape: Shape) -> std::result::Result<LightPatch, String> {
    let mut edit = LightPatch { position_mm: Some(array(centre)), ..Default::default() };
    match light.geometry {
        Geometry::Directional { .. } => return Ok(LightPatch { direction: Some(array(-axis)), ..Default::default() }),
        Geometry::Point { .. } => {}
        Geometry::Spot { .. } => edit.emitted_axis = Some(array(axis)),
        Geometry::Area { .. } => {
            let panel = panel(light).and_then(|panel| shaped(panel.shining(centre, axis)?, shape));
            return panel.map(|panel| panel_edit(&panel)).ok_or_else(|| "the area light cannot be turned there".into());
        }
    }
    Ok(edit)
}

fn shaped(panel: Panel, shape: Shape) -> Option<Panel> {
    let [u, v] = panel.sides;
    let sized = panel.resized([shape.width.unwrap_or_else(|| u.len()), shape.height.unwrap_or_else(|| v.len())])?;
    match shape.roll {
        Some(roll) => sized.rolled(roll),
        None => Some(sized),
    }
}

/// The edit that gives an area light the rectangle `panel`.
pub fn panel_edit(panel: &Panel) -> LightPatch {
    let [u, v] = panel.sides;
    LightPatch { position_mm: Some(array(panel.centre)), edge_u_mm: Some(array(u)), edge_v_mm: Some(array(v)), ..Default::default() }
}

/// The edit that places `light` for the point `contact`: `distance` away from it, or as far as it
/// is now. A light's intensity is never changed.
///
/// # Errors
/// For an operation the light has no place for, and for [`PlaceOperation::Orbit`], which picks no
/// point ([`orbited`]).
pub fn placed(
    light: &Light,
    operation: PlaceOperation,
    contact: &Contact,
    distance: Option<f64>,
    shape: Shape,
) -> std::result::Result<LightPatch, String> {
    let hit = contact.at.point();
    let now = source(light);
    let way = match operation {
        PlaceOperation::Reflection => contact.at.mirrored(contact.sight),
        PlaceOperation::Normal => contact.at.normal(),
        PlaceOperation::Aim => {
            let from = now.ok_or("a directional light has no position to aim from")?;
            let stand = Stand::of(from, hit).ok_or("the light stands on the picked point")?;
            return faced(light, from, -stand.way(), shape);
        }
        PlaceOperation::Orbit => return Err("orbit takes a target and a turn, not a picked point".into()),
    };
    let distance = distance.or_else(|| now.map(|now| now.dist(hit))).unwrap_or(1.0);
    faced(light, hit + way * distance, -way, shape)
}

/// The edit that brings `light` to `distance` from `target` along the line it stands on, facing it.
///
/// # Errors
/// For a directional light, and one that stands on the target.
pub fn at_distance(light: &Light, target: Vec3, distance: f64) -> std::result::Result<LightPatch, String> {
    let now = source(light).ok_or("a directional light has no distance")?;
    let stand = Stand::of(now, target).ok_or("the light stands on the target")?.at(distance);
    faced(light, stand.place(), -stand.way(), Shape::default())
}

/// The edit that turns `light` by `angle` radians about the line through `target` along `axis`, and
/// faces it to `target`. It stays as far from it as it is.
///
/// # Errors
/// For a directional light, one that stands on the target, and an axis with no direction.
pub fn orbited(light: &Light, target: Vec3, axis: Vec3, angle: f64, shape: Shape) -> std::result::Result<LightPatch, String> {
    let now = source(light).ok_or("a directional light has no position to orbit from")?;
    let stand = Stand::of(now, target).ok_or("the light stands on the target")?;
    let Some(panel) = panel(light) else {
        let stand = stand.turned(axis, angle).ok_or(NO_TURN)?;
        return faced(light, stand.place(), -stand.way(), shape);
    };
    // Facing the target first, the rectangle then turns with it as one piece.
    let turned = panel.shining(now, -stand.way()).and_then(|panel| panel.turned(target, axis, angle)).ok_or(NO_TURN)?;
    shaped(turned, shape).map(|panel| panel_edit(&panel)).ok_or_else(|| NO_TURN.into())
}

/// The first shown body between the picked point and `light`'s centre, by name.
///
/// # Errors
/// For a model that is not settled, and for a body the kernel could not test.
pub fn blocked(s: &Session, at: &MirrorPoint, light: &Light) -> Result<Option<String>> {
    product_scene::settled(s)?;
    let Some((start, way, room)) = at.way_out(shines_from(light), OFF_SURFACE_MM) else { return Ok(None) };
    let world = s.world_state()?;
    let shown: Vec<&ModelBody> = shown(s, &world.bodies).into_iter().filter_map(|index| world.bodies.get(index)).collect();
    let bodies: Vec<&solidcraft_kernel::Body> = shown.iter().map(|b| &b.body).collect();
    let mut first: Option<(f64, &ModelBody)> = None;
    for answer in solidcraft_kernel::fire_rays_at(&bodies, &[(start, way)], true).into_iter().flatten() {
        let (Some(body), hit) = (shown.get(answer.body), answer.hit?) else { continue };
        if hit.depth < room && first.is_none_or(|(depth, _)| hit.depth < depth) {
            first = Some((hit.depth, body));
        }
    }
    Ok(first.map(|(_, body)| body.name.clone()))
}

/// What a placed light is like: the numbers the command answers and the workspace shows.
pub fn describe(light: &Light, contact: Option<&Contact>, target: Vec3, blocked_by: Option<String>) -> Placement {
    let source = source(light);
    let way = shines_from(light).direction_from(target);
    let panel = panel(light);
    Placement {
        body: contact.map(|c| c.body.clone()),
        face: contact.map(|c| c.face),
        point_mm: array(target),
        normal: contact.map(|c| array(c.at.normal())),
        elevation_deg: contact.map(|c| c.at.elevation(c.sight).to_degrees()),
        source_direction: way.map(array),
        position_mm: source.map(array),
        distance_mm: source.map(|source| source.dist(target)),
        width_mm: panel.map(|p| p.sides[0].len()),
        height_mm: panel.map(|p| p.sides[1].len()),
        roll_deg: panel.and_then(|p| p.roll()).map(f64::to_degrees),
        intensity: light.intensity,
        blocked_by,
        estimate: contact.map(|c| c.estimate.clone()).unwrap_or_default(),
    }
}

/// The viewer of `camera`, for where its picture shows a reflection.
pub fn viewer(camera: &solidcraft_viewport::Camera) -> Viewer {
    if camera.fov > 0.0 { Viewer::At(camera.eye()) } else { Viewer::Toward(camera.basis().2) }
}

/// The sight line through the place `[x, y]` of `camera`'s picture, from 0 to 1 from its upper left
/// corner, for a picture `width` by `height`. It starts in front of the whole model.
///
/// # Errors
/// For a model that cannot be placed.
pub fn sight_line(s: &Session, camera: &solidcraft_viewport::Camera, [x, y]: [f64; 2], [width, height]: [f64; 2]) -> Result<(Vec3, Vec3)> {
    let (origin, direction) = camera.ray(x * width, y * height, width, height);
    if camera.fov > 0.0 {
        return Ok((origin, direction));
    }
    let world = s.world_state()?;
    let bounds = world.bodies.iter().map(|b| b.body.outline_bounds()).filter(|b| !b.is_empty());
    Ok((before_all(origin, direction, bounds.map(|b| ((b.min + b.max) * 0.5, b.diagonal()))), direction))
}
