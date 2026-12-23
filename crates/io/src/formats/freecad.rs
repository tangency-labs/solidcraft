//! FreeCAD, read through cadmpeg. Its feature history is `doc.open`'s to rebuild
//! ([`crate::native_cad_design`]); this reads its solids.

use super::{BrepRead, FREECAD_IMPORT, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::{IoError, Result, StepReader};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "fcstd",
    label: "FreeCAD",
    extensions: &["fcstd"],
    role: Role::Artifact,
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: FREECAD_IMPORT,
        native_only: true,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: None,
};

/// Read a file cadmpeg decodes, whose content says which program wrote it (a Rhino file can be
/// called `.FCStd`): into records with cadmpeg's reader, else restated as STEP.
pub(super) fn read(file: &SourceFile<'_>, options: &ReadOptions) -> Result<Imported> {
    let feature = if options.reader == StepReader::Cadmpeg {
        let records = crate::native_cad_records(file.bytes, file.path).map_err(IoError::Invalid)?;
        crate::records_import_feature(records, file.path, options.names)?
    } else {
        let (text, warnings) = crate::native_cad_to_step(file.bytes, file.path).map_err(IoError::Invalid)?;
        crate::restated_import_feature(text, warnings, file.bytes, file.path, options.names, None, options.step_mode)?
    };
    Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })))
}

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        read(file, options)
    }
}
