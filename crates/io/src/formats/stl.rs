//! STL, text or binary.

use super::{
    ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, MESH_SOLIDS, MESH_UNITS, ReadOptions, Role,
    STL_ENCODING, SourceFile, WriteKind, WriteRequest,
};
use crate::{IoError, Mesh, MeshFailures, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "stl",
    label: "STL",
    extensions: &["stl"],
    role: Role::Artifact,
    writes: &[&BINARY, &ASCII],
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
        options: &[STL_ENCODING, MESH_UNITS, MESH_SOLIDS],
        scope: ExportScope::Bodies,
        lossless: false,
    }),
};

pub(super) static BINARY: WriteKind = WriteKind {
    names: &["stl"],
    reply: "StlBinary",
    label: "STL",
    extension: "stl",
    takes: &["flat_faces", "lay_on_print_faces", "side_by_side", "units", "visible_only"],
    thumbnail: false,
    writer: &Stl { binary: true },
    cadmpeg: None,
};
pub(super) static ASCII: WriteKind = WriteKind {
    names: &["stla", "stl-ascii"],
    reply: "StlAscii",
    label: "STL",
    extension: "stl",
    takes: &[
        "face_names",
        "flat_faces",
        "lay_on_print_faces",
        "named_selections",
        "require_named_faces",
        "side_by_side",
        "solids",
        "units",
        "unnamed_solid",
        "visible_only",
    ],
    thumbnail: false,
    writer: &Stl { binary: false },
    cadmpeg: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (object, warnings) = crate::stl_mesh_object(file.bytes, file.path)?;
        crate::mesh_objects_read(vec![object], warnings, file.path, options.mm_per_unit, true)
    }
}

struct Stl {
    binary: bool,
}

impl FormatWriter for Stl {
    /// Each body welded on its own (as for 3MF), so shared vertices are written identically and
    /// the file is closed where faces meet.
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        let sel = what.selected()?;
        let (items, notes) = crate::per_placed_body(&sel, MeshFailures::KeepSuccessfulBodies, |b, body| {
            let (m, mut n) = crate::body_mesh(b, body, what.quality)?;
            let (positions, triangles, note) = crate::weld_body_mesh(&b.body, &m.positions, &m.triangles, self.binary);
            let scaled;
            let written = if what.mm_per_unit == 1.0 {
                &positions
            } else {
                scaled = cad_geom::export_mesh::scaled_positions(&positions, what.mm_per_unit);
                &scaled
            };
            n.extend(crate::welded_note(&b.name, note, written, &triangles, self.binary));
            Ok((Mesh { positions, triangles, ..Mesh::default() }, n))
        })?;
        let meshes: Vec<Mesh> = items.into_iter().map(|(_, m)| m).collect();
        if !self.binary {
            return Ok((crate::stl_ascii_in(&meshes, what.name, what.mm_per_unit).into_bytes(), notes));
        }
        let bytes = crate::stl_binary_in(&meshes, what.name, what.mm_per_unit);
        if crate::stl_binary_facet_count(&bytes) == 0 {
            return Err(IoError::Invalid("STL export produced no triangles at 32-bit float precision".into()));
        }
        Ok((bytes, notes))
    }
}
