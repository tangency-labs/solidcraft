//! Export Face as DXF (#21776): the outline and holes of one flat face as a 2D drawing at 1:1,
//! without a sketch made for it. The edges come from the projection a sketch on the face uses and
//! the entities from the sketch's DXF export, so lines, arcs and circles stay what they are.

use cad_values::{Plane, Vec3};
use serde_json::Value;
use solidcraft_geom::prelude::*;
use solidcraft_io::{DxfEntity, DxfLayer, DxfPathStyle};
use solidcraft_sketch::{LinkKind, Sketch};

use super::CommandSpec;
use crate::params::{bad, str_, vec3};
use crate::schema::face_dxf::ExportFaceDxfParams;
use crate::schema::sketch_import::{DxfExported, ExportDxfResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "file.export_face_dxf";
const CONTRACT: TypedContract<ExportFaceDxfParams> = TypedContract::new();
/// DXF's `$INSUNITS` for millimetres.
const MILLIMETRES: i32 = 4;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Face as DXF", crate::checked!("file.export_face_dxf", export))
    .icon("export")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ExportDxfResult>)
    .params("body: its name; point: [x, y, z] on a flat face of it, in mm; path?: .dxf file to write (else the DXF text is returned) → {path | dxf, entities}: the face's outline and holes at 1:1 in mm, as seen from outside the body, with lines, arcs, circles, ellipses and splines written as themselves. The drawing's 0,0 is the model origin seen square to the face. Flat faces of solid bodies only; the design is not changed")];

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_(p, "body").ok_or_else(|| bad(CMD, "give `body`"))?;
    let point = p.get("point").and_then(vec3).filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "`point` must be [x, y, z] of numbers"))?;
    if p.get("path").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err(bad(CMD, "`path` must be a string"));
    }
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
    let plane = drawing_plane(&face).ok_or_else(|| bad(CMD, "the face has no usable plane"))?;

    let outline = solidcraft_doc::project::resolve_face_indices(&world, &plane, LinkKind::Project, name, &[index], &Default::default(), None, false)?;
    // A sketch of its own, never added to the design: the sketch export turns its curves into entities.
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, outline.source, &outline.geom)?;
    let mut entities = Vec::new();
    for i in 0..sketch.curves.len() {
        for shape in super::sketch_import::curve_dxf_shapes(CMD, &sketch, i, DxfPathStyle::Exact, 1.0)? {
            entities.push(DxfEntity { layer: "0".into(), shape });
        }
    }
    if entities.is_empty() {
        return Err(bad(CMD, "the face has no edges to export, so no file was written"));
    }
    let text = solidcraft_io::write_dxf_drawing_units(&[DxfLayer::new("0", 7)], &entities, MILLIMETRES)?;

    let exported = match str_(p, "path").filter(|x| !x.trim().is_empty()) {
        Some(path) => {
            solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            DxfExported::Written { path: path.to_string(), entities: entities.len() }
        }
        None => DxfExported::Text { dxf: text, entities: entities.len() },
    };
    solidcraft_doc::json_layout::to_value(ExportDxfResult { exported, warnings: Vec::new(), param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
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
