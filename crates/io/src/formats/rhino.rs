//! Rhino, read through cadmpeg.

use super::{
    BREP_IMPORT, ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile, WriteKind,
    write::{Cadmpeg, FromDesign},
};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "3dm",
    label: "Rhino",
    extensions: &["3dm"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: true,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    // Written by cadmpeg from the design (`file.export`); FreeCAD is not, as cadmpeg cannot
    // write a new FreeCAD file yet.
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["3dm"],
    reply: "Rhino",
    label: "Rhino",
    extension: "3dm",
    takes: &["visible_only"],
    thumbnail: false,
    writer: &FromDesign("3dm (written from the design by cadmpeg; use file.export)"),
    cadmpeg: Some(Cadmpeg::As(solidcraft_cadmpeg::Format::Rhino)),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        super::freecad::read(file, options)
    }
}
