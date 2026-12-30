//! FreeCAD, read through cadmpeg. Its feature history is `doc.open`'s to rebuild
//! ([`crate::native_cad_design`]); this reads its solids.

use super::{
    BrepRead, FREECAD_IMPORT, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile, WriteKind,
    WriteRequest, write::Cadmpeg,
};
use crate::{HiddenShapes, IoError, LeftOut, Result, StepFeature, StepNames, StepReader};
use solidcraft_kernel::StepReadMode;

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
    let (mut feature, left_out) = if options.reader == StepReader::Cadmpeg {
        let records = crate::native_cad::native_cad_records_with(file.bytes, file.path, options.hidden).map_err(IoError::Invalid)?;
        let left_out = records.left_out;
        (crate::records_import_feature(records, file.path, options.names)?, left_out)
    } else {
        restated(file.bytes, file.path, options.names, options.hidden, options.step_mode)?
    };
    if options.hidden == HiddenShapes::Include
        && let solidcraft_doc::FeatureKind::Import { skip, .. } = &mut feature.kind
    {
        // The shapes the file hides are built too, and start hidden ([`StepFeature::invisible`]).
        skip.clear();
    }
    Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None, left_out })))
}

/// The solids of a file restated as STEP, with the shapes it hides as `hidden` asks, and which of
/// them were left out.
pub(crate) fn restated(bytes: &[u8], file: &str, names: StepNames, hidden: HiddenShapes, mode: StepReadMode) -> Result<(StepFeature, LeftOut)> {
    let read = crate::native_cad::native_cad_restated(bytes, file, hidden).map_err(IoError::Invalid)?;
    let mut feature = crate::restated_import_feature(read.step, read.warnings, bytes, file, names, None, mode)?;
    hide_places(&mut feature, &read.hidden_places);
    Ok((feature, read.left_out))
}

/// Start the bodies hidden that the placements named `hidden` hold, there alone
/// ([`StepFeature::invisible`]).
fn hide_places(feature: &mut StepFeature, hidden: &std::collections::HashSet<String>) {
    if hidden.is_empty() {
        return;
    }
    let mut next: Vec<_> = feature.import.tree.iter().map(|node| (node, false)).collect();
    while let Some((node, above)) = next.pop() {
        let hides = above || node.occurrence.as_ref().is_some_and(|name| hidden.contains(name));
        for body in node.bodies.iter().filter(|_| hides) {
            if let Some(invisible) = feature.invisible.get_mut(*body) {
                *invisible = true;
            }
        }
        next.extend(node.children.iter().map(|child| (child, hides)));
    }
}

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        read(file, options)
    }
}
