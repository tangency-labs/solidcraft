//! 3MF. It states its own units.

use super::{
    ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile, WriteKind,
    WriteRequest,
};
use crate::{MeshFailures, PartsAs, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "3mf",
    label: "3MF",
    extensions: &["3mf"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec { target: ImportTarget::Mesh, options: &[], native_only: false, also_as: &[], also_takes: &[], reader: Some(&Reader) }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["3mf"],
    reply: "ThreeMf",
    label: "3MF",
    extension: "3mf",
    takes: &["flat_faces", "lay_on_print_faces", "objects", "side_by_side", "visible_only"],
    thumbnail: true,
    writer: &Writer { tagged: false },
    cadmpeg: None,
};
pub(super) static TAGGED_KIND: WriteKind = WriteKind {
    names: &["3mf-tagged"],
    reply: "ThreeMfTagged",
    label: "3MF",
    extension: "3mf",
    takes: &["flat_faces", "lay_on_print_faces", "objects", "side_by_side", "visible_only"],
    thumbnail: true,
    writer: &Writer { tagged: true },
    cadmpeg: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (objects, warnings) = crate::read_3mf(file.bytes)?;
        crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false)
    }
}

struct Writer {
    /// Each triangle carries its B-rep face.
    tagged: bool,
}

impl FormatWriter for Writer {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        let sel = what.selected()?;
        // The Save As Mesh dialog passes every body the user selected, including Select All.
        // Reject an incomplete selection before a caller writes the file.
        let failures = if what.bodies.is_empty() { MeshFailures::KeepSuccessfulBodies } else { MeshFailures::RequireAllSelected };
        // Face tags promise a mesh per body with no transform (docs/formats/3mf-face-tags.md),
        // and a file sent to a slicer keeps each body an object of its own mesh (#28199). So does one
        // written into a slicer's project (#34951): its place on the bed is measured on the meshes.
        let share = !self.tagged && what.parts_as == PartsAs::Components && what.project.is_none();
        let (objects, copies, notes) = crate::threemf_objects(&sel, failures, self.tagged, share, what.quality)?;
        let index = |n: &String| objects.iter().position(|o| &o.name == n);
        let parts: Vec<(String, Vec<usize>)> = what.parts.iter().map(|(p, names)| (p.clone(), names.iter().filter_map(index).collect())).collect();
        let meta = crate::threemf_metadata(what.meta);
        let bytes = match what.project {
            Some(project) => crate::write_3mf_into_project(&objects, &parts, &meta, what.thumbnail, what.parts_as, project)?,
            None => crate::threemf::write_3mf_placed(&objects, &copies, &parts, &meta, what.thumbnail, what.parts_as)?,
        };
        Ok((bytes, notes))
    }
}
