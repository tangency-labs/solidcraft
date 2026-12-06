//! `solid.lattice`: fill a box with a strut lattice or a network gyroid (#18155). The body is a mesh
//! within a proved distance of the exact surface, with a proved volume, made for export and
//! printing; no later feature models on it. The maths is `solidcraft_feature_lattice`; the feature
//! is `FeatureKind::Lattice`.

use serde_json::Value;
use solidcraft_doc::FeatureKind;
use solidcraft_feature_lattice::{CellKind, Fill, Grade, LatticeSpec, Limits, Vec3};

use super::CommandSpec;
use super::features::add_feature;
use crate::params::bad;
use crate::schema::lattice::{LatticeFillParam, LatticeParams, LatticeResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const LATTICE_CONTRACT: TypedContract<LatticeParams> = TypedContract::new();

/// The tolerance when none is given, in millimetres.
pub const DEFAULT_TOLERANCE: f64 = 0.2;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("solid.lattice", "Lattice", crate::checked!("solid.lattice", lattice))
    .begins_edit()
    .icon("perforate")
    .contract(&LATTICE_CONTRACT)
    .output(output_schema_for::<LatticeResult>)
    .params(
        "fill: cubic|body_centred|face_centred|octet|gyroid; size: number (the cell's edge, or the gyroid's period, mm); radius?: number (struts only: the strut radius, mm, less than half of size); level?: number (gyroid only: the solid is where the gyroid function is at most level, strictly between -1.5 and 1.5, default 0); grade?: {from: [x,y,z], to: [x,y,z], end: number} (the radius or level is its given value at from, end at to, linear between and held past them); min, max: [x,y,z] (the box's corners, mm; the lattice is anchored at min); tolerance?: number (the largest distance between the mesh and the exact surface, mm, default 0.2); name?. Makes a new mesh body: every point of its mesh is within the reported deviation of the exact surface and every point of the surface within it of the mesh, and the exact volume lies between volume_min and volume_max. The body is terminal, for export (STL, 3MF) and printing: it is a mesh, so no later feature models on it. A tolerance that needs too many grid cells is refused, never returned without its proof → feature, deviation, volume_min, volume_max, triangles, pieces",
    )];

fn lattice(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.lattice";
    let params: LatticeParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let grade = |given: f64| match params.grade {
        None => Grade::Constant { value: given },
        Some(g) => Grade::Linear { from: point(g.from), to: point(g.to), start: given, end: g.end },
    };
    let cell = match params.fill {
        LatticeFillParam::Cubic => Some(CellKind::Cubic),
        LatticeFillParam::BodyCentred => Some(CellKind::BodyCentred),
        LatticeFillParam::FaceCentred => Some(CellKind::FaceCentred),
        LatticeFillParam::Octet => Some(CellKind::Octet),
        LatticeFillParam::Gyroid => None,
    };
    let fill = match cell {
        Some(cell) => {
            if params.level.is_some() {
                return Err(bad(cmd, "`level` is for a gyroid; struts take `radius`"));
            }
            let radius = params.radius.ok_or_else(|| bad(cmd, "struts need a `radius`"))?;
            Fill::Struts { cell, size: params.size, radius: grade(radius) }
        }
        None => {
            if params.radius.is_some() {
                return Err(bad(cmd, "`radius` is for struts; a gyroid takes `level`"));
            }
            Fill::Gyroid { period: params.size, level: grade(params.level.unwrap_or(0.0)) }
        }
    };
    let spec = LatticeSpec { fill, min: point(params.min), max: point(params.max), tolerance: params.tolerance.unwrap_or(DEFAULT_TOLERANCE) };
    // Built here first, so a refused lattice is refused with its cause before the design changes;
    // the feature's evaluation reuses this build.
    let mesh = solidcraft_feature_lattice::build_cached(&spec, &Limits::default()).map_err(|e| bad(cmd, e.to_string()))?;
    let mut result = add_feature(s, p, FeatureKind::Lattice { spec })?;
    result["deviation"] = mesh.deviation.into();
    result["volume_min"] = mesh.volume[0].into();
    result["volume_max"] = mesh.volume[1].into();
    result["triangles"] = mesh.triangle_count().into();
    result["pieces"] = mesh.pieces.into();
    Ok(result)
}

fn point(p: [f64; 3]) -> Vec3 {
    Vec3 { x: p[0], y: p[1], z: p[2] }
}

#[cfg(test)]
#[path = "lattice_tests.rs"]
mod tests;
