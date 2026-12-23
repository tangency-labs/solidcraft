//! Scans that are lines of numbers: XYZ, PTS and ASC.

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::Result;

pub static XYZ: FormatSpec = FormatSpec {
    id: "xyz",
    label: "XYZ point cloud",
    extensions: &["xyz"],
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

pub static PTS: FormatSpec = FormatSpec {
    id: "pts",
    label: "PTS point cloud",
    extensions: &["pts"],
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

/// The same text as XYZ under another name.
pub static ASC: FormatSpec = FormatSpec {
    id: "asc",
    label: "ASC point cloud",
    extensions: &["asc"],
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
        let cloud = crate::point_cloud::read_with(file.bytes, options.mm_per_unit, options.max_points, None)?;
        Ok(Imported::PointCloud(Box::new(cloud)))
    }
}
