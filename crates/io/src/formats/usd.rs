//! OpenUSD, read through cadmpeg: its meshes, or its exact geometry where it has it.

use super::{
    BrepRead, ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, MeshRead, ReadOptions, Role, SourceFile,
    USD_GEOMETRY,
};
use crate::Result;

/// Read through cadmpeg: meshes as mesh bodies and the prim tree as components, turned to Z up
/// when the file says Y is up; with `geometry: exact`, its B-reps as B-rep bodies of an Import
/// feature instead. Written through cadmpeg from the STEP the bodies make: exact B-rep and
/// meshes, in metres with Z up; the extension picks the encoding.
pub static FORMAT: FormatSpec = FormatSpec {
    id: "usd",
    label: "OpenUSD",
    extensions: &["usd", "usda", "usdc", "usdz"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Mesh,
        options: &[USD_GEOMETRY],
        native_only: false,
        also_as: &[ImportTarget::Brep],
        also_takes: &["up"],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        if want == ImportTarget::Brep {
            let (feature, y_up) = crate::usd_import_feature(file.bytes, file.path, options.names)?;
            return Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: Some(y_up) })));
        }
        let (import, y_up) = crate::read_usd(file.bytes, file.path)?;
        Ok(Imported::Mesh(Box::new(MeshRead { import, y_up: Some(y_up), prepared: None })))
    }
}
