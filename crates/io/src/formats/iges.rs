//! IGES, restated as STEP by SolidCraft's own reader or, when asked, read by cadmpeg's.

use super::{
    BREP_IMPORT, BrepRead, ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role,
    SourceFile, WriteKind, WriteRequest, write::Cadmpeg,
};
use crate::{IoError, Result, StepReader};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "iges",
    label: "IGES",
    extensions: &["igs", "iges"],
    role: Role::Artifact,
    writes: &[&KIND],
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

pub(super) static KIND: WriteKind = WriteKind {
    names: &["igs", "iges"],
    reply: "Iges",
    label: "IGES",
    extension: "igs",
    takes: &["sketch_curves", "visible_only", "writer"],
    thumbnail: false,
    writer: &Writer,
    cadmpeg: Some(Cadmpeg::As(solidcraft_cadmpeg::Format::Iges)),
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
            crate::restated_import_feature(text, warnings, file.bytes, file.path, options.names, None)?
        };
        Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })))
    }
}

struct Writer;

impl FormatWriter for Writer {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        what.exact_only()?;
        let (exact, notes) = crate::exact_bodies(&what.selected()?, "IGES", !what.curves.is_empty())?;
        let exchange: Vec<std::borrow::Cow<'_, solidcraft_kernel::Body>> =
            exact.iter().map(|b| b.exchange_body()).collect::<std::result::Result<_, _>>()?;
        let bodies: Vec<solidcraft_kernel::ExportBody> = exact
            .iter()
            .zip(&exchange)
            .map(|(b, body)| solidcraft_kernel::ExportBody { name: b.name.clone(), body: body.as_ref(), color: b.body.color() })
            .collect();
        let header = crate::step_header(format!("{}.igs", what.name), what.meta);
        Ok((solidcraft_kernel::iges_export_bodies_with_curves(&bodies, what.curves, &header)?.into_bytes(), notes))
    }
}
