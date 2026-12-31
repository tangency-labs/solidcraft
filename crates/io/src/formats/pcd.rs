//! PCD.

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

/// The Point Cloud Library's file: text, binary or compressed.
pub static FORMAT: FormatSpec = FormatSpec {
    id: "pcd",
    label: "PCD point cloud",
    extensions: &["pcd"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec {
        target: ImportTarget::PointCloud,
        options: &[],
        native_only: false,
        also_as: &[],
        also_takes: &["units"],
        reader: Some(&Reader),
    }),
    export: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let cloud = crate::point_cloud::read_with(file.bytes, options.mm_per_unit, options.max_points, Some(crate::pcd::read_pcd_cloud))?;
        Ok(Imported::PointCloud(Box::new(cloud)))
    }
}
