//! E57, always in metres.

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

/// The open file for laser scans (ASTM E2807), often several scans of a site in one file.
pub static FORMAT: FormatSpec = FormatSpec {
    id: "e57",
    label: "E57 point cloud",
    extensions: &["e57"],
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
        let cloud = crate::point_cloud::read_with(file.bytes, options.mm_per_unit, options.max_points, Some(crate::e57::read_e57_cloud))?;
        Ok(Imported::PointCloud(Box::new(cloud)))
    }

    fn unit(&self) -> (&'static str, f64) {
        ("m", 1000.0)
    }
}
