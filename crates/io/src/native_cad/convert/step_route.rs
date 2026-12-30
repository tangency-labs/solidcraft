//! The STEP route a FreeCAD or Rhino file takes by default: cadmpeg decodes the file into its
//! neutral model and writes that as STEP AP214, which SolidCraft's STEP reader then reads and the
//! Import feature keeps like any STEP file. The records route ([`crate::StepReader::Cadmpeg`],
//! the Preferences switch "Import with cadmpeg", off by default) reads the same model straight
//! into B-rep records instead. Both are read by `crates/cadmpeg`; this route through
//! `solidcraft_cadmpeg::staged::restate_as_step` until RFC 0021's step 4 removes it.

use solidcraft_cadmpeg::HiddenShapes;
use solidcraft_cadmpeg::staged::Restated;

/// Restate a FreeCAD or Rhino file (`file` is its name) as STEP text, with the losses
/// and warnings cadmpeg reported. Panics inside cadmpeg become errors.
pub fn native_cad_to_step(bytes: &[u8], file: &str) -> Result<(String, Vec<String>), String> {
    native_cad_restated(bytes, file, HiddenShapes::default()).map(|r| (r.step, r.warnings))
}

/// [`native_cad_to_step`], with the shapes a FreeCAD file hides as `hidden` asks, and which of
/// them were left out.
pub(crate) fn native_cad_restated(bytes: &[u8], file: &str, hidden: HiddenShapes) -> Result<Restated, String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    solidcraft_kernel::guard("cadmpeg import", || to_step(&name, bytes, hidden).map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| match e
    {
        solidcraft_kernel::KernelError::Invalid(m) => m,
        e => e.to_string(),
    })
}

/// The STEP items of a native CAD file that its solids import leaves out: a FreeCAD body's
/// hidden intermediate shapes. A Rhino file's hidden objects are its own visibility, which the
/// file's user asked to keep, so none are left out; the format is the one cadmpeg detects in
/// the bytes, not the file's name (a Rhino file can be called `.FCStd`).
pub(crate) fn hidden_items(file: &str, bytes: &[u8], step: &str) -> std::collections::HashSet<u64> {
    if crate::is_native_cad_path(file) && crate::detects_freecad(bytes) { invisible_items(step) } else { Default::default() }
}

/// The STEP items a FreeCAD restatement marks invisible: a body's intermediate shapes (each Pad
/// and Pocket, the tool shapes, sketch wires), which FreeCAD hides and only its body's own shape
/// shows. Their bodies are left out of the import ([`crate::StepFeature`]'s `skip`).
pub(crate) fn invisible_items(step: &str) -> std::collections::HashSet<u64> {
    let mut out = std::collections::HashSet::new();
    let mut rest = step;
    while let Some(at) = rest.find("INVISIBILITY(") {
        let after = rest.get(at + "INVISIBILITY(".len()..).unwrap_or_default();
        let list = after.split_once(';').map_or(after, |(l, _)| l);
        out.extend(list.split('#').skip(1).filter_map(|n| n.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u64>().ok()));
        rest = after;
    }
    out
}

fn to_step(name: &str, bytes: &[u8], hidden: HiddenShapes) -> Result<Restated, String> {
    if !crate::NATIVE_CAD_EXTS.contains(&super::super::extension(name).as_str()) {
        return Err(format!("{name}: not supported (FreeCAD .FCStd and Rhino .3dm only)"));
    }
    solidcraft_cadmpeg::staged::restate_as_step(name, bytes, super::super::cadmpeg_limit(), hidden).map_err(crate::limits::import_error)
}
