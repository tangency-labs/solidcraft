//! Export through cadmpeg: the design is resolved into an [`solidcraft_cadmpeg::ExportModel`]
//! ([`super::cadir_out`]) and `crates/cadmpeg` writes the file; what it could not carry is the
//! export's warnings. `solidcraft_cadmpeg::export` says what each format leaves out: OpenUSD, Rhino
//! and IGES are written, STEP when asked for (`file.export`'s `writer: cadmpeg`; SolidCraft's own
//! writers are the default), and FreeCAD is refused.

use super::cadir_out::{add_meshes, export_model};
use crate::Format;

/// Why a FreeCAD file is not written.
pub(crate) const FREECAD_REFUSED: &str = solidcraft_cadmpeg::FREECAD_REFUSED;

/// The bodies of `world` (all when `bodies` is empty) as a `format` file called `file`, written by
/// cadmpeg, with what the file could not carry: the design's components and placements when no
/// bodies are chosen and the format holds them, each mesh at `quality`, and what `options` asks for.
#[allow(clippy::too_many_arguments)]
pub(super) fn from_design(
    doc: &solidcraft_doc::Document,
    model: &solidcraft_doc::ModelState,
    world: &solidcraft_doc::ModelState,
    bodies: &[String],
    options: &super::CadmpegOptions,
    file: &str,
    quality: crate::MeshQuality,
    format: Format,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let write = solidcraft_cadmpeg::ExportOptions {
        name: file.to_string(),
        physics: options.physics,
        meshes_only: options.meshes_only,
        simulation: options.simulation.clone(),
        root_name: options.root_name.clone(),
        component_names: options.component_names,
    };
    let (to, needs) = match format {
        Format::Usd => (Some(solidcraft_cadmpeg::Format::Usd), solidcraft_cadmpeg::needs(solidcraft_cadmpeg::Format::Usd, &write)),
        Format::Rhino => (Some(solidcraft_cadmpeg::Format::Rhino), solidcraft_cadmpeg::needs(solidcraft_cadmpeg::Format::Rhino, &write)),
        Format::FreeCad => (Some(solidcraft_cadmpeg::Format::FreeCad), solidcraft_cadmpeg::needs(solidcraft_cadmpeg::Format::FreeCad, &write)),
        Format::Iges => (Some(solidcraft_cadmpeg::Format::Iges), solidcraft_cadmpeg::needs(solidcraft_cadmpeg::Format::Iges, &write)),
        Format::Step => (None, solidcraft_cadmpeg::staged::step_needs(&write)),
        other => return Err(format!("{name}: {other:?} is not written through cadmpeg")),
    };
    let mut export = export_model(doc, model, world, bodies, options, quality, needs);
    let send = |m: &solidcraft_cadmpeg::ExportModel| match to {
        Some(to) => solidcraft_cadmpeg::export(m, to, &write),
        None => solidcraft_cadmpeg::staged::export_step(m, &write),
    };
    // A body whose exact shape the writer cannot write is meshed only when it asks, once.
    let exported = match send(&export) {
        Err(solidcraft_cadmpeg::ExchangeError::MeshesWanted(wanted)) => {
            add_meshes(doc, model, world, bodies, quality, &mut export, &wanted);
            match send(&export) {
                Err(solidcraft_cadmpeg::ExchangeError::MeshesWanted(again)) => Err(solidcraft_cadmpeg::ExchangeError::Internal(format!(
                    "the bodies {again:?} asked for a mesh again: no mesh was made for them"
                ))),
                done => done,
            }
        }
        done => done,
    };
    exported.map(|e| (e.bytes, e.warnings)).map_err(|e| e.to_string())
}
