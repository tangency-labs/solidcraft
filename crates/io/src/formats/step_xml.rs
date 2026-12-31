//! STEP XML: an assembly whose parts are in STEP files of their own.

use super::{BREP_IMPORT, BrepRead, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::{IoError, Result, step_package, step_xml};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "step-xml",
    label: "STEP XML",
    extensions: &["stpx", "stpxz"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: false,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: None,
};

struct Reader;

impl FormatReader for Reader {
    /// For a caller that wants one file's solids. `doc.open` and `file.insert_step` read the
    /// assembly, with its part files, before they come here.
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let bytes = &step_package::open(file.bytes, None).map_err(|e| IoError::Invalid(e.to_string()))?.bytes;
        if !step_xml::is_xml(bytes) {
            // STEP in its text form, under this name.
            let name = step_package::unpacked_name(file.path);
            let feature = crate::step_text_import_feature(bytes, name, options.names, None, options.step_mode)?;
            return Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })));
        }
        step_xml::read(bytes)?;
        Err(IoError::Invalid(
            "a STEP XML file holds no solids, only the names of the STEP files its parts are in: open it, or insert it with file.insert_step".into(),
        ))
    }
}
