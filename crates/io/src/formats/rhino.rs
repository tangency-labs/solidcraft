//! Rhino, read through cadmpeg.

use super::{BREP_IMPORT, ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "3dm",
    label: "Rhino",
    extensions: &["3dm"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: true,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    // Written by cadmpeg from the design (`file.export`); FreeCAD is not, as cadmpeg cannot
    // write a new FreeCAD file yet.
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        super::freecad::read(file, options)
    }
}
