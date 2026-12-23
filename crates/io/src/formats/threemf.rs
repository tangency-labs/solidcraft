//! 3MF. It states its own units.

use super::{ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "3mf",
    label: "3MF",
    extensions: &["3mf"],
    role: Role::Artifact,
    import: Some(ImportSpec { target: ImportTarget::Mesh, options: &[], native_only: false, also_as: &[], also_takes: &[], reader: Some(&Reader) }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (objects, warnings) = crate::read_3mf(file.bytes)?;
        crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false)
    }
}
