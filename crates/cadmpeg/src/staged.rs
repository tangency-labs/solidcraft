//! What `crates/io` still reads from cadmpeg beside [`crate::import`] and [`crate::export`], until
//! RFC 0021's steps 4 and 5 remove it:
//!
//! - [`restate_as_step`]: a FreeCAD or Rhino file as STEP text, the route those files take by
//!   default until RFC step 4 reads them straight to records.
//! - [`step_records`]: a STEP file read with cadmpeg's STEP decoder, until step 5 leaves STEP to
//!   SolidCraft's own reader.
//! - [`export_step`] and [`step_needs`]: a model written as STEP by cadmpeg's STEP writer, until
//!   step 5.
//!
//! [`restate_as_step`] and [`step_records`] are the only functions here that name a cadmpeg type
//! inside. The module is hidden from the documentation and goes when its last caller does. None of
//! it is guarded: each caller in `crates/io` guards its call.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder, target::TargetRequest};
use cadmpeg_ir::document::CadIr;

use crate::{ExchangeError, decode::decode, records};

/// A FreeCAD or Rhino file (`name`, its extension `.fcstd` or `.3dm`) restated as STEP AP214 by
/// cadmpeg's STEP writer, with the losses and warnings cadmpeg reported. The body members FreeCAD
/// shows only through its body are written invisible (cadmpeg's reader hides them), and the swept surfaces cadmpeg's FreeCAD
/// reader keeps in their source form are restated as the sweeps the writer writes exactly.
pub fn restate_as_step(name: &str, bytes: &[u8], max_bytes: u64) -> Result<(String, Vec<String>), ExchangeError> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) = decode(name, &ext, bytes, &["fcstd", "rhino"], max_bytes)?;
    restate(name, bytes, max_bytes, &format, decoded).map_err(ExchangeError::Unreadable)
}

fn restate(name: &str, bytes: &[u8], max_bytes: u64, format: &str, decoded: DecodeResult) -> Result<(String, Vec<String>), String> {
    let (mut ir, report, fidelity) = decoded.into_parts();
    crate::decode::name_freecad_bodies(&mut ir);
    crate::decode::hide_unshown(&mut ir);
    crate::decode::fold_freecad_bodies(&mut ir);
    crate::freecad_storeys::hide_storey_copies(&mut ir);
    restate_swept_surfaces(&mut ir);
    // The writer has no form for a trimmed ellipse of a placed solid, which cadmpeg states as a
    // stretched and then placed circle, and would leave its faces out.
    crate::cadir::restate_stretched_ellipses(&mut ir);
    if !report.geometry_transferred() {
        return Err(format!("{name}: no geometry could be read from this {format} file"));
    }
    let mut warnings: Vec<String> = report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();

    if format == "fcstd" {
        omit_placed_edge_bases(&mut ir);
    }
    crate::decode::validated(name, format, &mut ir, bytes, max_bytes, &mut warnings)?;

    // Write it as STEP AP214.
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Explicit("ap214")))
        .map_err(|e| format!("{name}: could not restate as STEP: {e}"))?;
    let losses = &plan.report().losses;
    if losses.iter().any(|l| l.code.to_string() == "step/export.no-exportable-solids") {
        return Err(format!("{name}: this {format} file has no solids that can be imported"));
    }
    warnings.extend(losses.iter().map(|l| format!("{}: {}", l.code, l.message)));
    let mut out = Vec::new();
    plan.write_to(&mut out).map_err(|e| e.to_string())?;
    let step = String::from_utf8(out).map_err(|e| e.to_string())?;
    Ok((name_unnamed_products(step, name), warnings))
}

/// A FreeCAD compound can place a face on its own. Its edge curves then carry their bases
/// by value, but the reader also lists the original curves. Written separately, they become
/// free STEP curves and the import warns that it lost them. Keep any base an edge uses
/// directly, including a wire edge that validation may later set aside.
fn omit_placed_edge_bases(ir: &mut CadIr) {
    use std::collections::{HashMap, HashSet};

    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let g = &mut ir.geometry;
    // A construction may itself refer to the base by id. Leave those models alone.
    if !g.procedural_curves.is_empty() || !g.procedural_surfaces.is_empty() {
        return;
    }
    let mut placed = g
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Transformed(p)) => Some((curve, p.basis())),
            _ => None,
        })
        .peekable();
    if placed.peek().is_none() {
        return;
    }
    let faced: HashSet<_> = g.coedges.iter().map(|c| c.edge.as_str()).collect();
    let mut used = HashSet::new();
    let mut on_face = HashSet::new();
    for edge in &g.edges {
        if let Some(id) = edge.carrier.curve() {
            used.insert(id.as_str());
            if faced.contains(edge.id.as_str()) {
                on_face.insert(id.as_str());
            }
        }
    }
    let unused: HashMap<_, _> = g.curves.iter().filter(|c| !used.contains(c.id.as_str())).map(|c| (c.id.as_str(), c)).collect();
    let mut omit = HashSet::new();
    for (curve, basis) in placed.filter(|(c, _)| on_face.contains(c.id.as_str())) {
        // The FCStd reader appends an escaped @ and a placement hash to the source id.
        // Match that exact record: a separate curve can have the very same geometry.
        let Some((id, hash)) = curve.id.as_str().rsplit_once("%40") else { continue };
        if !id.starts_with("fcstd:model:curve#") || hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Some(base) = unused.get(id) else { continue };
        if curve.source_object.is_some()
            && curve.source_object == base.source_object
            && curve.parameter_range == base.parameter_range
            && matches!(&base.geometry, CurveGeometry::Solved(original) if original == basis)
        {
            omit.insert(base.id.clone());
        }
    }
    g.curves.retain(|c| !omit.contains(&c.id));
}

/// cadmpeg's STEP writer calls a product it has no name for `cadmpeg_model`; name it after the
/// file instead, written as a STEP string so quotes and letters such as `ü` come through. A build
/// with no kernel to write STEP strings keeps `cadmpeg_model` rather than write a blank name.
pub(crate) fn name_unnamed_products(step: String, file: &str) -> String {
    const PLACEHOLDER: &str = "'cadmpeg_model'";
    let stem = std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if stem.trim().is_empty() || !step.contains(PLACEHOLDER) {
        return step;
    }
    match solidcraft_kernel::step_string(&stem) {
        Some(name) => step.replace(PLACEHOLDER, &name),
        None => step,
    }
}

/// Restate in `ir` the surfaces of extrusion and of revolution cadmpeg's FreeCAD reader keeps
/// in their source form, which its STEP writer has no entity for (it samples them as B-splines
/// or, where it cannot, leaves their faces out), as the linear sweep and the axis revolution it
/// writes exactly: an extrusion whose directrix runs its own way, and a whole turn whose angle
/// is its first parameter. Others stay as they are.
fn restate_swept_surfaces(ir: &mut CadIr) {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as D;
    use cadmpeg_ir::geometry::surface_payloads::{AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction};
    for surface in &mut ir.geometry.procedural_surfaces {
        let restated = match surface.definition() {
            D::Extrusion(c) if !c.revision_form().and_then(|f| f.flags.first().copied()).unwrap_or(false) => {
                LinearSweepSurfaceConstruction::try_new(c.directrix().clone(), c.direction().get()).ok().map(D::LinearSweep)
            }
            D::Revolution(c)
                if *c.transposed()
                    && c.angular_parameter_interval().is_none()
                    && c.revision_form().is_none()
                    && c.angular_interval().lower().abs() <= 1e-12
                    && (c.angular_interval().upper() - std::f64::consts::TAU).abs() <= 1e-12 =>
            {
                Some(D::AxisRevolution(AxisRevolutionSurfaceConstruction::from_parts(c.directrix().clone(), c.axis_origin(), c.axis_direction())))
            }
            _ => None,
        };
        if let Some(d) = restated {
            surface.edit_definition(|old| *old = d);
        }
    }
}

/// A STEP file (`name`) read by cadmpeg's STEP decoder into records written by `system`, as the
/// files [`crate::import`] reads are, its colours kept, with what cadmpeg could not bring over.
/// The caller normalises the header and names the program from it.
pub fn step_records(
    name: &str,
    bytes: &[u8],
    system: &str,
    max_bytes: u64,
) -> Result<(solidcraft_kernel::ImportRecords, Vec<String>), ExchangeError> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (codec, decoded) = decode(name, &ext, bytes, &["step"], max_bytes)?;
    let (ir, report, _) = decoded.into_parts();
    let (records, warnings, _) = records::records_of(name, &codec, ir, &report, bytes, max_bytes, &|_| system.to_string(), true, false, None)?;
    Ok((records, warnings))
}

/// `model` written as a STEP AP242 file by cadmpeg's STEP writer, as [`crate::export`] writes the
/// other formats.
pub fn export_step(model: &crate::ExportModel, options: &crate::ExportOptions) -> Result<crate::Exported, crate::ExchangeError> {
    solidcraft_kernel::guard("cadmpeg STEP export", || Ok(crate::export_write::write(model, crate::export_write::Target::Step, options)))
        .unwrap_or_else(|e| Err(crate::ExchangeError::Internal(e.to_string())))
}

/// What [`export_step`] reads of a model with `options`.
pub fn step_needs(options: &crate::ExportOptions) -> crate::ExportNeeds {
    crate::export_write::needs(crate::export_write::Target::Step, options)
}
