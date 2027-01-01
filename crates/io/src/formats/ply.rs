//! PLY: a scan's points, or its faces as a mesh.

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "ply",
    label: "PLY point cloud",
    extensions: &["ply"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec {
        target: ImportTarget::PointCloud,
        options: &[],
        native_only: false,
        also_as: &[ImportTarget::Mesh],
        also_takes: &["units"],
        reader: Some(&Reader),
    }),
    export: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        if want == ImportTarget::Mesh {
            let (objects, warnings) = crate::read_ply_mesh(file.bytes, &crate::mesh_stem(file.path))?;
            return crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false);
        }
        // An empty file is no PLY: it is refused for having no points.
        let table: Option<crate::point_cloud::CloudTable> = if file.bytes.is_empty() { None } else { Some(crate::ply_complex::read_ply_cloud) };
        let cloud = crate::point_cloud::read_with(file.bytes, options.mm_per_unit, options.max_points, table)?;
        Ok(Imported::PointCloud(Box::new(cloud)))
    }

    fn detects(&self, bytes: &[u8]) -> bool {
        crate::ply::is_ply(bytes)
    }
}
