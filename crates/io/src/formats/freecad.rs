//! FreeCAD, read through cadmpeg. Its feature history is `doc.open`'s to rebuild
//! ([`crate::native_cad_design`]); this reads its solids.

use super::{
    BrepRead, FREECAD_IMPORT, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile, WriteKind,
    WriteRequest, write::Cadmpeg,
};
use crate::{HiddenShapes, IoError, Result, StepFeature, StepNames, StepReader};
use solidcraft_cadmpeg::LeftOut;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "fcstd",
    label: "FreeCAD",
    extensions: &["fcstd"],
    role: Role::Artifact,
    writes: &[&KIND],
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

/// Named so that an export can say why it is not written yet: cadmpeg cannot write a new FreeCAD file.
pub(super) static KIND: WriteKind = WriteKind {
    names: &["fcstd"],
    reply: "FreeCad",
    label: "FreeCAD",
    extension: "fcstd",
    takes: &["visible_only"],
    thumbnail: false,
    writer: &Refused,
    cadmpeg: Some(Cadmpeg::As(solidcraft_cadmpeg::Format::FreeCad)),
};

struct Refused;

impl FormatWriter for Refused {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        what.selected()?;
        Err(IoError::Invalid(solidcraft_cadmpeg::FREECAD_REFUSED.into()))
    }
}

/// Read a file cadmpeg decodes, whose content says which program wrote it (a Rhino file can be
/// called `.FCStd`): into records with cadmpeg's reader, else restated as STEP.
pub(super) fn read(file: &SourceFile<'_>, options: &ReadOptions) -> Result<Imported> {
    let mut feature = if options.reader == StepReader::Cadmpeg {
        let records = crate::native_cad::native_cad_records_with(file.bytes, file.path, options.hidden).map_err(IoError::Invalid)?;
        crate::records_import_feature(records, file.path, options.names)?
    } else {
        restated(file.bytes, file.path, options.names, options.hidden)?.0
    };
    settle_hidden(&mut feature, file.path, options.hidden);
    Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None })))
}

/// The solids of a file restated as STEP, with the shapes it hides as `hidden` asks, and which of
/// them were left out.
pub(crate) fn restated(bytes: &[u8], file: &str, names: StepNames, hidden: HiddenShapes) -> Result<(StepFeature, LeftOut)> {
    let read = crate::native_cad::native_cad_restated(bytes, file, hidden).map_err(IoError::Invalid)?;
    Ok((crate::restated_import_feature(read.step, read.warnings, bytes, file, names, None)?, read.left_out))
}

/// The bodies that are hidden without being hidden shapes of their own, as those of a hidden group
/// are: built, to start hidden ([`StepFeature::invisible`]), when `hidden` asks for them, else left
/// unbuilt with a warning that says how many.
fn settle_hidden(feature: &mut StepFeature, file: &str, hidden: HiddenShapes) {
    let solidcraft_doc::FeatureKind::Import { skip, .. } = &mut feature.kind else { return };
    match (hidden, skip.len()) {
        (_, 0) => {}
        (HiddenShapes::Include, _) => skip.clear(),
        (HiddenShapes::LeaveOut, n) => feature.warnings.insert(
            0,
            format!(
                "{}: {n} bod{} in groups or links the file hides left out; import the file with `include_hidden: true` to bring them in, hidden",
                crate::native_cad::file_name(file),
                if n == 1 { "y" } else { "ies" },
            ),
        ),
    }
}

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        read(file, options)
    }
}
