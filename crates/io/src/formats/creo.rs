//! Creo parts and assemblies, read through cadmpeg.

use super::{BREP_IMPORT, BrepRead, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::{IoError, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "creo",
    label: "Creo",
    // Creo saves each version as its own file (`part.prt.3`): [`for_path`] reads past the number.
    extensions: &["prt", "asm"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: true,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        // Into records whichever reader is chosen: an assembly's parts are files of their own, which
        // the STEP route cannot follow.
        let records = crate::native_cad_records(file.bytes, file.path).map_err(IoError::Invalid)?;
        let feature = crate::records_import_feature(records, &crate::creo_unversioned(file.path), options.names)?;
        Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None, left_out: Default::default() })))
    }

    fn detects(&self, bytes: &[u8]) -> bool {
        solidcraft_cadmpeg::detect(bytes) == Some(solidcraft_cadmpeg::Format::Creo)
    }
}
