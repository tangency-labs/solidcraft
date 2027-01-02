//! OBJ.

use super::{
    ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, MESH_SOLIDS, MESH_UNITS, ReadOptions, Role,
    SourceFile, WriteKind, WriteRequest,
};
use crate::{MeshFailures, ObjBody, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "obj",
    label: "OBJ",
    extensions: &["obj"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec {
        target: ImportTarget::Mesh,
        options: &[],
        native_only: false,
        also_as: &[],
        also_takes: &["units"],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec {
        command: "file.export",
        format: None,
        options: &[MESH_UNITS, MESH_SOLIDS],
        scope: ExportScope::Bodies,
        lossless: false,
    }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["obj"],
    reply: "Obj",
    label: "OBJ",
    extension: "obj",
    takes: &[
        "face_names",
        "feature_edges",
        "flat_faces",
        "named_selections",
        "require_named_faces",
        "require_watertight",
        "solids",
        "stamp",
        "units",
        "unnamed_solid",
        "visible_only",
    ],
    thumbnail: false,
    writer: &Writer,
    cadmpeg: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (objects, warnings) = crate::obj::read_obj(file.bytes, &crate::mesh_stem(file.path), &mut *file.load)?;
        crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false)
    }
}

struct Writer;

impl FormatWriter for Writer {
    /// One file, so no material library: a mesh file that names a library nobody wrote would come
    /// out in the reader's default grey.
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        let sel = what.selected()?;
        let (items, mut notes) = crate::per_placed_body(&sel, MeshFailures::KeepSuccessfulBodies, |b, body| crate::body_mesh(b, body, what.quality))?;
        let bodies: Vec<ObjBody<'_>> = items.iter().map(|(b, mesh)| ObjBody { name: b.name.as_str(), mesh, color: None }).collect();
        let checks: Vec<Option<bool>> = items.iter().map(|(b, _)| crate::topology_check(&b.body)).collect();
        let files = crate::obj_files_checked_in(&bodies, &checks, "", what.mm_per_unit);
        crate::finish_mesh_topology()?;
        notes.extend(files.warnings);
        Ok((files.obj.into_bytes(), notes))
    }
}
