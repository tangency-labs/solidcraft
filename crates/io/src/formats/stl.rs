//! STL, text or binary.

use super::{ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, STL_ENCODING, SourceFile};
use cad_values::Vec3;

use crate::{IoError, MeshObject, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "stl",
    label: "STL",
    extensions: &["stl"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Mesh,
        options: &[],
        native_only: false,
        also_as: &[],
        also_takes: &["units"],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[STL_ENCODING], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let stem = crate::mesh_stem(file.path);
        let facets = crate::read_stl(file.bytes)?;
        if facets.is_empty() {
            return Err(IoError::Invalid("STL has no triangles".into()));
        }
        let positions: Vec<Vec3> = facets.iter().flatten().map(|v| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64)).collect();
        let n = u32::try_from(facets.len()).map_err(|_| IoError::Invalid("STL too large".into()))?;
        // Freed before the body is built from the copy.
        drop(facets);
        let triangles = (0..n).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
        let object = MeshObject { name: stem, positions, triangles, ..Default::default() };
        crate::mesh_objects_read(vec![object], Vec::new(), file.path, options.mm_per_unit, true)
    }
}
