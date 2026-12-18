//! Export Face as DXF (#21776): the outline and holes of one flat face as a 2D drawing at 1:1,
//! without a sketch made for it. The edges come from the projection a sketch on the face uses and
//! the entities from the sketch's DXF export, so lines, arcs and circles stay what they are. The
//! window's preview and the file are the same [`FaceDrawing`].

use cad_geom::Aabb2;
use cad_geom::det::DetMath;
use cad_geom::sketch::{arc_bounds, plane_dir_to_world, seg_polyline};
use cad_values::{Plane, Seg2, Vec2, Vec3};
use serde_json::Value;
use solidcraft_geom::prelude::*;
use solidcraft_io::{DxfEntity, DxfLayer, DxfPathStyle};
use solidcraft_sketch::{LinkKind, Sketch};

use super::{CommandSpec, DxfUnits};
use crate::params::{bad, str_, vec3};
use crate::schema::face_dxf::ExportFaceDxfParams;
use crate::schema::sketch_import::{DxfExported, ExportDxfResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "file.export_face_dxf";
const CONTRACT: TypedContract<ExportFaceDxfParams> = TypedContract::new();
/// How closely (mm) a free-form edge is followed for the drawing's size and its preview. Lines and
/// arcs are measured exactly.
const FOLLOW_TOL: f64 = 1e-3;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Face as DXF", crate::checked!("file.export_face_dxf", export))
    .icon("export")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ExportDxfResult>)
    .params("body: its name; point: [x, y, z] on a flat face of it, in mm; path?: .dxf file to write (else the DXF text is returned); units?: mm (default) or inches; angle?: degrees to turn the drawing counter-clockwise, -360 to 360 (default 0); mirror?: true flips it left to right before it is turned; origin?: model (default: 0,0 is the model origin seen square to the face) or corner (the drawing's lower-left corner); layers?: single (default: all on layer 0) or roles (openings on CUT, then the outline on OUTLINE) → {path | dxf, entities}: the face's outline and openings at 1:1, as seen from outside the body, with lines, arcs, circles, ellipses and splines written as themselves. The rim of a pocket or blind hole is an opening too. Flat faces of solid bodies only; the design is not changed")];

/// How the drawing is laid out and written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Layout {
    units: DxfUnits,
    /// Degrees counter-clockwise, after `mirror`.
    angle: f64,
    mirror: bool,
    /// The drawing's lower-left corner at 0,0, not the model origin.
    corner: bool,
    /// The outline on OUTLINE and the openings on CUT, not everything on layer 0.
    roles: bool,
}

impl Layout {
    fn read(p: &Value) -> Result<Layout> {
        let given = |key: &str| p.get(key).filter(|v| !v.is_null());
        let word = |key: &str| given(key).map(|v| v.as_str().map(str::to_ascii_lowercase).unwrap_or_default());
        Ok(Layout {
            units: match word("units") {
                None => DxfUnits::default(),
                Some(units) => super::dxf_units(&units).ok_or_else(|| bad(CMD, "`units` must be mm or inches"))?,
            },
            angle: match given("angle") {
                None => 0.0,
                Some(v) => v.as_f64().filter(|a| a.abs() <= 360.0).ok_or_else(|| bad(CMD, "`angle` must be a number of degrees from -360 to 360"))?,
            },
            mirror: match given("mirror") {
                None => false,
                Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`mirror` must be true or false"))?,
            },
            corner: match word("origin").as_deref() {
                None | Some("model") => false,
                Some("corner") => true,
                Some(_) => return Err(bad(CMD, "`origin` must be model or corner")),
            },
            roles: match word("layers") {
                None => false,
                Some(layers) => !super::dxf_layers(&layers).ok_or_else(|| bad(CMD, "`layers` must be single or roles"))?,
            },
        })
    }
}

/// One edge of a [`FaceDrawing`], as points to draw it through.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceDrawingCurve {
    pub points: Vec<Vec2>,
    /// It bounds an opening in the face, not the face's outline.
    pub opening: bool,
}

/// The drawing `file.export_face_dxf` writes for the same parameters, in mm, for its preview.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceDrawing {
    pub curves: Vec<FaceDrawingCurve>,
    /// The box around it.
    pub bounds: Aabb2,
}

/// What `file.export_face_dxf` would write for `p`, without writing it.
pub fn face_drawing(s: &Session, p: &Value) -> Result<FaceDrawing> {
    let (sketch, layout) = outline(s, p)?;
    let openings = if layout.roles { openings(&sketch)? } else { Vec::new() };
    let curves = (0..sketch.curves.len())
        .map(|i| FaceDrawingCurve { points: points(&sketch, i), opening: openings.get(i) == Some(&true) })
        .filter(|c| c.points.len() > 1)
        .collect();
    Ok(FaceDrawing { curves, bounds: bounds(&sketch) })
}

fn points(sketch: &Sketch, i: usize) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::new();
    for seg in sketch.exact_pieces(i) {
        let piece = seg_polyline(&seg, FOLLOW_TOL);
        let joined = out.last().zip(piece.first()).is_some_and(|(a, b)| a == b);
        out.extend(piece.into_iter().skip(usize::from(joined)));
    }
    out
}

fn bounds(sketch: &Sketch) -> Aabb2 {
    let mut out: Vec<Vec2> = Vec::new();
    for seg in (0..sketch.curves.len()).flat_map(|i| sketch.exact_pieces(i)) {
        match seg {
            Seg2::Arc { center, radius, start, sweep } => {
                let b = arc_bounds(center, radius, start, sweep);
                out.extend([b.min, b.max]);
            }
            _ => out.extend(seg_polyline(&seg, FOLLOW_TOL)),
        }
    }
    out.into_iter().collect()
}

/// For each curve, whether it bounds an opening in the face.
fn openings(sketch: &Sketch) -> Result<Vec<bool>> {
    openings_found(sketch, solidcraft_sketch::find_profiles_checked(sketch))
}

/// [`openings`] from a profile search: a search that was cut short is refused, since a curve it
/// missed would be written as the outline.
fn openings_found(sketch: &Sketch, search: solidcraft_sketch::ProfileSearch) -> Result<Vec<bool>> {
    if search.incomplete {
        return Err(bad(CMD, "the face has too many edges to tell its openings from its outline: choose All on one layer"));
    }
    let ids: std::collections::HashSet<&str> = search.profiles.iter().flat_map(|p| p.hole_curves.iter().flatten()).map(String::as_str).collect();
    Ok(sketch.curves.iter().map(|c| ids.contains(c.id.as_str())).collect())
}

/// The face's edges as `p` lays them out, in mm, in a sketch that is never added to the design.
fn outline(s: &Session, p: &Value) -> Result<(Sketch, Layout)> {
    let layout = Layout::read(p)?;
    let name = str_(p, "body").ok_or_else(|| bad(CMD, "give `body`"))?;
    let point = p.get("point").and_then(vec3).filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "`point` must be [x, y, z] of numbers"))?;
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
    if body.body.is_mesh() {
        return Err(bad(CMD, "a mesh body has no exact faces to export: convert it to a solid first"));
    }
    if body.is_surface() {
        return Err(bad(CMD, "only a solid body's face can be exported: this is a surface body"));
    }
    let index = face_at(body, point)?;
    let face = body.body.planar_face(index).ok_or_else(|| bad(CMD, "only a flat face can be exported as a DXF"))?;
    let mut plane = drawing_plane(&face).map(|plane| laid_out(plane, &layout)).ok_or_else(|| bad(CMD, "the face has no usable plane"))?;
    let on = |plane: &Plane| -> Result<Sketch> {
        let outline =
            solidcraft_doc::project::resolve_face_indices(&world, plane, LinkKind::Project, name, &[index], &Default::default(), None, false)?;
        let mut sketch = Sketch::default();
        sketch.add_link(LinkKind::Project, outline.source, &outline.geom)?;
        if sketch.curves.is_empty() {
            return Err(bad(CMD, "the face has no edges to export, so no file was written"));
        }
        Ok(sketch)
    };
    let mut sketch = on(&plane)?;
    if layout.corner {
        plane.origin = plane.to_world(bounds(&sketch).min);
        sketch = on(&plane)?;
    }
    Ok((sketch, layout))
}

/// `plane` with its axes mirrored and turned so that a drawing made on it comes out mirrored and
/// turned. Quarter turns swap the axes exactly, so straight edges stay exactly straight.
fn laid_out(plane: Plane, layout: &Layout) -> Plane {
    let (sin, cos) = match layout.angle.rem_euclid(360.0) {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        angle => angle.to_radians().det_sin_cos(),
    };
    // The new axes in the plane's own terms; mirrored, its x axis points the other way first.
    let flip = if layout.mirror { -1.0 } else { 1.0 };
    let (x, y) = (Vec2::new(flip * cos, -sin), Vec2::new(flip * sin, cos));
    Plane { origin: plane.origin, x: plane_dir_to_world(&plane, x), y: plane_dir_to_world(&plane, y) }
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("path").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err(bad(CMD, "`path` must be a string"));
    }
    let (sketch, layout) = outline(s, p)?;
    let openings = if layout.roles { openings(&sketch)? } else { Vec::new() };
    let (mut entities, mut outer) = (Vec::new(), Vec::new());
    for i in 0..sketch.curves.len() {
        let opening = openings.get(i) == Some(&true);
        let layer = match (layout.roles, opening) {
            (false, _) => "0",
            (true, true) => "CUT",
            (true, false) => "OUTLINE",
        };
        // Openings first, so a program that follows the file's order cuts them before the part is loose.
        let to = if layout.roles && !opening { &mut outer } else { &mut entities };
        for shape in super::sketch_import::curve_dxf_shapes(CMD, &sketch, i, DxfPathStyle::Exact, layout.units.scale())? {
            to.push(DxfEntity { layer: layer.into(), shape });
        }
    }
    entities.append(&mut outer);
    // The layer colours of the flat pattern's DXF.
    let layers = if layout.roles { vec![DxfLayer::new("OUTLINE", 7), DxfLayer::new("CUT", 4)] } else { vec![DxfLayer::new("0", 7)] };
    let text = solidcraft_io::write_dxf_drawing_units(&layers, &entities, layout.units.insunits())?;

    let exported = match str_(p, "path").filter(|x| !x.trim().is_empty()) {
        Some(path) => {
            solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            DxfExported::Written { path: path.to_string(), entities: entities.len() }
        }
        None => DxfExported::Text { dxf: text, entities: entities.len() },
    };
    serde_json::to_value(ExportDxfResult { exported, warnings: Vec::new(), param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// The one face of `body` that holds `point`, decided on the exact faces. The second reach takes a
/// point given in rounded numbers. A point on an edge or a corner lies on several faces, and which
/// of them is meant is not guessed.
fn face_at(body: &solidcraft_doc::ModelBody, point: Vec3) -> Result<usize> {
    let size = body.body.size();
    let faces = [1e-6, 1e-4].iter().map(|k| solidcraft_doc::appearance::faces_within(body, point, size * k + 1e-9)).find(|f| !f.is_empty());
    match faces.as_deref() {
        Some([face]) => Ok(*face),
        Some(_) => Err(bad(CMD, "`point` is on an edge shared by several faces: give a point inside the face")),
        None => Err(bad(CMD, "no face of the body at `point`")),
    }
}

/// The plane the drawing is made on: `face`'s, seen from outside the body so the drawing is not
/// mirrored, with the axes a sketch on a plane of that direction has and its 0,0 under the model
/// origin.
fn drawing_plane(face: &Plane) -> Option<Plane> {
    let through_origin = Plane::from_normal(Vec3::ZERO, face.normal())?;
    Some(through_origin.offset(through_origin.height(face.origin)))
}

#[cfg(test)]
#[path = "face_dxf_tests.rs"]
mod tests;
