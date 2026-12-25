//! STEP, read by SolidCraft's own reader or, when asked, by cadmpeg's.

use super::{
    BrepRead, ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role, STEP_IMPORT,
    SourceFile, WriteKind, WriteRequest, write::Cadmpeg,
};
use crate::{IoError, Result, StepReader};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "step",
    label: "STEP",
    extensions: &["step", "stp"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: STEP_IMPORT,
        native_only: false,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["step", "stp"],
    reply: "Step",
    label: "STEP",
    extension: "step",
    takes: &["instance_suffix", "sketch_curves", "stamp", "visible_only", "writer"],
    thumbnail: false,
    writer: &Writer,
    cadmpeg: Some(Cadmpeg::Step),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let feature = if options.reader == StepReader::Cadmpeg {
            let records = crate::cadmpeg_step_records(file.bytes, file.path).map_err(IoError::Invalid)?;
            crate::records_import_feature(records, file.path, options.names)?
        } else {
            crate::step_text_import_feature(file.bytes, file.path, options.names, options.body_index)?
        };
        Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })))
    }
}

struct Writer;

impl FormatWriter for Writer {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        what.exact_only()?;
        let (bytes, notes, _) = crate::export_step_bodies(&what.selected()?, what.curves, what.name, what.meta, Default::default(), None, None)?;
        Ok((bytes, notes))
    }
}
