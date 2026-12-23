//! IGES, restated as STEP by SolidCraft's own reader or, when asked, read by cadmpeg's.

use super::{
    BREP_IMPORT, BrepRead, ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile,
};
use crate::{IoError, Result, StepReader};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "iges",
    label: "IGES",
    extensions: &["igs", "iges"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: false,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let feature = if options.reader == StepReader::Cadmpeg {
            let records = crate::cadmpeg_iges_records(file.bytes, file.path).map_err(IoError::Invalid)?;
            crate::records_import_feature(records, file.path, options.names)?
        } else {
            let decoder = crate::iges_decoder(file.bytes);
            let (text, warnings) = solidcraft_kernel::iges_to_step_bytes(file.bytes, &decoder).map_err(IoError::Invalid)?;
            crate::restated_import_feature(text, warnings, file.bytes, file.path, options.names, None, options.step_mode)?
        };
        Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })))
    }
}
