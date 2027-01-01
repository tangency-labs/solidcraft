//! Place the pattern of a saved surface on its body (#45633): its origin on a point or a hole, a
//! side along an edge, turned, mirrored, with its repeat in mm. The picks are read from the exact
//! model; the frame itself is `cad_geom::texture_frame`'s, and is saved in one place, the binding's
//! [`SurfaceFrame`].

use cad_geom::texture_frame::{FrameRefusal, TextureFrame, dropped_onto};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::construct::{self, GeoRef};
use solidcraft_doc::render_surface::{FrameSpace, RenderBodyTarget, SavedSurface, SurfaceFrame};
use solidcraft_doc::{Mat, ModelBody, ModelState};
use solidcraft_feature_mesh_fit::ops::scan_align::DirectionInput;
use solidcraft_geom::{MeshGeom, PlaneGeom};

use crate::cmd::scan_align::{ResolvedPlane, resolve_direction, resolve_plane};
use crate::params::{bad, vec3};
use crate::schema::TypedContract;
use crate::schema::render_bindings::{PlaceSpace, PlacedFrame, SurfacePlaceParams, SurfacePlaced};
use crate::{Result, Session};

const COMMAND: &str = "render.surface.place";
const PLANE: &str = "`plane` must be xy, yz or zx, a plane's name, or {face: [x, y, z]} for a flat face";
pub(super) const CONTRACT: TypedContract<SurfacePlaceParams> = TypedContract::new();

fn array(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn refused(what: &str, why: FrameRefusal) -> crate::EngineError {
    let why = match why {
        FrameRefusal::NotFinite => "a value is not a finite number",
        FrameRefusal::NoPlane => "the mapping plane has no direction",
        FrameRefusal::NoDirection => "the two points are the same, so they give no direction",
        FrameRefusal::SquareToPlane => {
            "the direction is square to the mapping plane, so it has no direction in it: pick one that runs along the plane"
        }
        FrameRefusal::Repeat => "a repeat must be from 0.001 to 1000000 mm",
    };
    bad(COMMAND, format!("`{what}`: {why}"))
}

/// The point of `{key: [x, y, z]}`, when `v` is that.
fn picked(v: &Value, key: &str) -> Option<Result<Vec3>> {
    let at = v.as_object().filter(|o| o.len() == 1)?.get(key)?;
    Some(vec3(at).filter(|p| p.is_finite()).ok_or_else(|| bad(COMMAND, format!("`{key}` must be a point, as [x, y, z]"))))
}

/// The plane the pattern is laid in: a point on it where a face gives one, and its normal.
fn plane(s: &Session, world: &ModelState, v: &Value) -> Result<(Option<Vec3>, Vec3)> {
    if let Some(name) = v.as_str() {
        return match name.to_ascii_lowercase().as_str() {
            "xy" => Ok((None, Vec3::Z)),
            "yz" => Ok((None, Vec3::X)),
            "zx" => Ok((None, Vec3::Y)),
            _ => match resolve_plane(s, v, COMMAND)? {
                ResolvedPlane::Explicit { origin: [x, y, z], normal: [i, j, k] } => Ok((Some(Vec3::new(x, y, z)), Vec3::new(i, j, k))),
                ResolvedPlane::Points(_) => Err(bad(COMMAND, PLANE)),
            },
        };
    }
    let at = picked(v, "face").ok_or_else(|| bad(COMMAND, PLANE))??;
    let flat = construct::planar_face_plane(world, at).map_err(|e| bad(COMMAND, format!("`plane.face` must lie on a flat face: {e}")))?;
    Ok((Some(dropped_onto(at, flat.origin, flat.normal()).map_err(|e| refused("plane", e))?), flat.normal()))
}

/// Where the pattern starts: a point, a corner of the model, the centre of a round edge, or where
/// the axis of a round face (a hole's wall) crosses the mapping plane at the height picked.
fn origin(s: &Session, world: &ModelState, v: &Value, normal: Vec3) -> Result<Vec3> {
    let doc = s.placed_document();
    if let Some(at) = vec3(v) {
        return Some(at).filter(|p| p.is_finite()).ok_or_else(|| refused("origin", FrameRefusal::NotFinite));
    }
    if let Some(at) = picked(v, "vertex") {
        return construct::measured_vertex(&doc, world, at?, None).map_err(|e| bad(COMMAND, format!("`origin.vertex`: {e}")));
    }
    if let Some(at) = picked(v, "edge") {
        let edge = GeoRef::Edge { at: at?, name: None };
        if construct::straight_direction(&doc, &s.doc.evaluation_values(), world, &edge).is_ok() {
            return Err(bad(COMMAND, "`origin.edge` must be a round edge, whose centre is the origin: this one is straight"));
        }
        return construct::measured_axis(&doc, world, &edge)
            .map(|(centre, _)| centre)
            .map_err(|e| bad(COMMAND, format!("`origin.edge` must be a round edge, whose centre is the origin: {e}")));
    }
    if let Some(at) = picked(v, "face") {
        let at = at?;
        if let Ok(flat) = construct::planar_face_plane(world, at) {
            return dropped_onto(at, flat.origin, flat.normal()).map_err(|e| refused("origin", e));
        }
        let (on, axis) = construct::measured_axis(&doc, world, &GeoRef::Face { at, name: None, body: None })
            .map_err(|e| bad(COMMAND, format!("`origin.face` must be a flat face or the wall of a round hole: {e}")))?;
        return cad_values::Plane::from_normal(at, normal)
            .and_then(|level| level.intersect_ray(on, axis))
            .ok_or_else(|| bad(COMMAND, "`origin.face`: the axis of the face runs along the mapping plane, so it gives no point in it"));
    }
    Err(bad(COMMAND, "`origin` must be a point as [x, y, z], or one of {vertex}, {edge} and {face} with a point on it"))
}

fn binding<'a>(s: &'a Session, input: &SurfacePlaceParams) -> Result<&'a SavedSurface> {
    super::require_saved_setup(s, &input.name, COMMAND)?;
    input.target.validate().map_err(|e| bad(COMMAND, e.to_string()))?;
    let setup = s.doc.render.setups.get(&input.name);
    setup
        .and_then(|setup| setup.surfaces.iter().find(|b| b.target == input.target))
        .ok_or_else(|| bad(COMMAND, format!("render setup `{}` has no surface maps on this body: save them first", input.name)))
}

/// Where the body of `target` stands in the design now.
fn placed<'a>(s: &Session, world: &'a ModelState, input: &SurfacePlaceParams) -> Result<(&'a ModelBody, Mat)> {
    let names = super::surface_bindings::targets(s, COMMAND)?;
    names
        .get(&input.target)
        .and_then(|name| world.body(name))
        .map(|body| (body, *body.source_transform))
        .ok_or_else(|| super::stale_target(COMMAND, "surface", &input.target, "is missing or changed; explicit rebinding required"))
}

/// The renderer takes at most 128 repeats either way from the origin.
fn check_reach(frame: SurfaceFrame, body: &ModelBody) -> Result<()> {
    let bounds = body.mesh().bounds();
    for x in [bounds.min.x, bounds.max.x] {
        for y in [bounds.min.y, bounds.max.y] {
            for z in [bounds.min.z, bounds.max.z] {
                frame.planar().uv(Vec3::new(x, y, z)).map_err(|_| {
                    bad(COMMAND, "the pattern would repeat more than 128 times from its origin to the far side of the body: make the repeat larger")
                })?;
            }
        }
    }
    Ok(())
}

/// The frame `input` asks for, in the design and as it is saved.
fn solve(s: &Session, input: &SurfacePlaceParams) -> Result<(SurfaceFrame, SurfaceFrame)> {
    let saved = binding(s, input)?;
    let world = s.world_state()?;
    let (body, placement) = placed(s, &world, input)?;
    let wrong = |e: solidcraft_doc::DocError| bad(COMMAND, e.to_string());
    let old = saved.local_frame.in_design(&placement).map_err(wrong)?;
    let now = old.texture();

    let (on, normal) = match &input.plane {
        Some(v) => plane(s, &world, v)?,
        None => (None, now.normal().ok_or_else(|| refused("plane", FrameRefusal::NoPlane))?),
    };
    let mut at = match &input.origin {
        Some(v) => origin(s, &world, v, normal)?,
        None => now.origin,
    };
    if let Some(on) = on {
        at = dropped_onto(at, on, normal).map_err(|e| refused("origin", e))?;
    }
    let along = match &input.direction {
        Some(v) => match resolve_direction(s, v, COMMAND)? {
            DirectionInput::Vector([x, y, z]) => Vec3::new(x, y, z),
            DirectionInput::Points { from: [ax, ay, az], to: [bx, by, bz] } => Vec3::new(bx, by, bz) - Vec3::new(ax, ay, az),
        },
        None => now.along_in(normal).map_err(|e| refused("direction", e))?,
    };
    // Said apart from a repeat's refusal, which `new` gives too.
    cad_geom::texture_frame::in_plane(along, normal).map_err(|e| refused("direction", e))?;
    let frame = TextureFrame::new(at, normal, along, input.turn_rad, input.repeat_mm.unwrap_or(now.repeat()), input.mirrored.unwrap_or(now.mirrored))
        .map_err(|e| refused("repeat_mm", e))?;
    let space = match input.space {
        Some(PlaceSpace::Part) => FrameSpace::Part,
        Some(PlaceSpace::Design) => FrameSpace::Design,
        None => old.space,
    };
    let design = SurfaceFrame::new(frame, space);
    check_reach(design, body)?;
    let kept = match space {
        FrameSpace::Part => {
            let back = solidcraft_doc::mat_inverse(&placement).ok_or_else(|| bad(COMMAND, "the body's placement cannot be undone"))?;
            design.carried(&back).map_err(wrong)?
        }
        FrameSpace::Design => design,
    };
    // Nothing asked for: the saved numbers stay, without a round trip through the placement.
    let asked = input.plane.is_some()
        || input.origin.is_some()
        || input.direction.is_some()
        || input.repeat_mm.is_some()
        || input.turn_rad != 0.0
        || design.mirrored != old.mirrored
        || space != old.space;
    Ok(if asked { (design, kept) } else { (old, saved.local_frame) })
}

fn reply(input: SurfacePlaceParams, frame: SurfaceFrame, setup: Option<Value>) -> Result<SurfacePlaced> {
    let texture = frame.texture();
    let normal = texture.normal().ok_or_else(|| refused("plane", FrameRefusal::NoPlane))?;
    Ok(SurfacePlaced {
        preview: setup.is_none(),
        setup,
        frame: PlacedFrame {
            origin: frame.origin,
            u: frame.u,
            v: frame.v,
            normal: array(normal),
            repeat_mm: texture.repeat(),
            mirrored: frame.mirrored,
            space: if frame.space == FrameSpace::Design { PlaceSpace::Design } else { PlaceSpace::Part },
        },
        name: input.name,
        param_warnings: Vec::new(),
    })
}

/// Where `params` would put the pattern, without changing the design: what the window draws while
/// it is open, and its surface as the live picture takes it.
pub fn preview_place(s: &Session, params: &Value) -> Result<(SurfacePlaced, SavedSurface)> {
    let input: SurfacePlaceParams = serde_json::from_value(params.clone()).map_err(|e| bad(COMMAND, e.to_string()))?;
    let (design, kept) = solve(s, &input)?;
    let surface = SavedSurface { local_frame: kept, ..binding(s, &input)?.clone() };
    Ok((reply(input, design, None)?, surface))
}

/// The body called `name` as a render setup's bindings say it, now.
pub fn body_target(s: &Session, name: &str) -> Option<RenderBodyTarget> {
    super::surface_bindings::targets(s, COMMAND).ok()?.into_iter().find(|(_, body)| body == name).map(|(target, _)| target)
}

/// The name of the body `target` says, now.
pub fn target_body(s: &Session, target: &RenderBodyTarget) -> Option<String> {
    super::surface_bindings::targets(s, COMMAND).ok()?.remove(target)
}

pub(super) fn place(s: &mut Session, params: &Value) -> Result<Value> {
    let input: SurfacePlaceParams = serde_json::from_value(params.clone()).map_err(|e| bad(COMMAND, e.to_string()))?;
    let (design, kept) = solve(s, &input)?;
    let setup = if input.preview {
        None
    } else {
        let surface = SavedSurface { local_frame: kept, ..binding(s, &input)?.clone() };
        let mut setup = super::patched_settings(s, &input.name, &serde_json::json!({}), COMMAND)?;
        setup.surfaces.set(surface, true).map_err(|e| bad(COMMAND, e.to_string()))?;
        Some(super::surface_bindings::save(s, &input.name, &setup, COMMAND)?)
    };
    serde_json::to_value(reply(input, design, setup)?).map_err(|e| bad(COMMAND, e.to_string()))
}
