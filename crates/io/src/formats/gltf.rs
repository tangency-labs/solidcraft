//! glTF, text or binary: its nodes are the components, and it always has Y up.

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, MeshRead, ReadOptions, Role, SourceFile, UP_Y};
use crate::Result;

pub static FORMAT: FormatSpec = FormatSpec {
    id: "gltf",
    label: "glTF",
    extensions: &["glb", "gltf"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec {
        target: ImportTarget::Mesh,
        options: &[UP_Y],
        native_only: false,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, _options: &ReadOptions) -> Result<Imported> {
        let import = crate::read_gltf(file.bytes, file.path, file.load)?;
        Ok(Imported::Mesh(Box::new(MeshRead { import, y_up: Some(true), prepared: None })))
    }
}
