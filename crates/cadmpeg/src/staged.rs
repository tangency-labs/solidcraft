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
use cadmpeg_ir::codec::write::{EncodeInput, target::TargetRequest};
use cadmpeg_ir::document::CadIr;

use crate::{HiddenShapes, LeftOut, records};

/// `bytes` (a file called `name`, extension `ext`) decoded with the codec cadmpeg detects from the
/// bytes, else the one the extension names, if it is one of `codecs` (cadmpeg codec ids), under
/// decode caps scaled with the size limit `max_bytes`. Returns the codec id and the whole model.
fn decode(name: &str, ext: &str, bytes: &[u8], codecs: &[&str], max_bytes: u64) -> Result<(String, DecodeResult), String> {
    crate::decode::decode(name, ext, bytes, codecs, max_bytes).map_err(|e| e.to_string())
}

/// A file restated as STEP text ([`restate_as_step`]).
pub struct Restated {
    pub step: String,
    /// What cadmpeg could not bring over, and what was left out.
    pub warnings: Vec<String>,
    /// The hidden shapes left out.
    pub left_out: LeftOut,
    /// The names of the placements a FreeCAD file hides, which its STEP text does not say in a way
    /// SolidCraft's STEP reader reads: only a body is hidden there, wherever it is placed.
    pub hidden_places: std::collections::HashSet<String>,
}

/// A FreeCAD or Rhino file (`name`, its extension `.fcstd` or `.3dm`) restated as STEP AP214 by
/// cadmpeg's STEP writer, with the losses and warnings cadmpeg reported. The shapes a FreeCAD file
/// hides are left out, or written invisible, as `hidden` asks, and the swept surfaces cadmpeg's
/// FreeCAD reader keeps in their source form are restated as the sweeps the writer writes exactly.
pub fn restate_as_step(name: &str, bytes: &[u8], max_bytes: u64, hidden: HiddenShapes) -> Result<Restated, String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) = decode(name, &ext, bytes, &["fcstd", "rhino"], max_bytes)?;
    let (mut ir, report, fidelity) = decoded.into_parts();
    let mut warnings = Vec::new();
    let (left_out, _) = crate::decode::settle_freecad(name, &mut ir, hidden, false, &mut warnings);
    let hidden_places = crate::hidden::hidden_places(&ir);
    restate_swept_surfaces(&mut ir);
    if !report.geometry_transferred() {
        return Err(format!("{name}: no geometry could be read from this {format} file"));
    }
    warnings.extend(report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)));

    crate::decode::validated(name, &format, &mut ir, bytes, max_bytes, &mut warnings)?;

    // Write it as STEP AP214.
    let plan = cadmpeg_registry::build_encoder(cadmpeg_registry::Format::Step)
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
    Ok(Restated { step: name_unnamed_products(step, name), warnings, left_out, hidden_places })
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
pub fn step_records(name: &str, bytes: &[u8], system: &str, max_bytes: u64) -> Result<(solidcraft_kernel::ImportRecords, Vec<String>), String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (codec, decoded) = decode(name, &ext, bytes, &["step"], max_bytes)?;
    let (ir, report, _) = decoded.into_parts();
    let (records, warnings, ..) =
        records::records_of(name, &codec, ir, &report, bytes, max_bytes, &|_| system.to_string(), true, false, None, HiddenShapes::default())
            .map_err(|e| e.to_string())?;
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
