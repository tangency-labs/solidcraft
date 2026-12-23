//! OBJ.

use super::{ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "obj",
    label: "OBJ",
    extensions: &["obj"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Mesh,
        options: &[],
        native_only: false,
        also_as: &[],
        also_takes: &["units"],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (objects, warnings) = crate::obj::read_obj(file.bytes, &crate::mesh_stem(file.path))?;
        crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false)
    }
}
