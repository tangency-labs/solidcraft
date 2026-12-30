//! FBX: its objects are the components, and it says its own unit and axes.

use super::{
    ExportScope, ExportSpec, FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, MeshRead, OptionKind, OptionSpec, ReadOptions, Role,
    SourceFile, WriteKind, write::FromDesign,
};
use crate::{Result, scene_files};

/// The programs a file can be for, as `fbx_preset` names them, and their names.
pub const PRESETS: &[(&str, &str)] = &[("blender", "Blender 4.5 LTS"), ("unity", "Unity 2022.3 LTS")];

/// The program a file is for: its axes and FBX version.
const PRESET: OptionSpec = OptionSpec { param: "fbx_preset", label: "Preset", kind: OptionKind::Choice { choices: PRESETS, default: 0 } };

/// A file the preset's program reads all of.
const CUSTOM: OptionSpec = OptionSpec { param: "fbx_custom", label: "Custom FBX", kind: OptionKind::Bool { default: false } };

pub static FORMAT: FormatSpec = FormatSpec {
    id: "fbx",
    label: "FBX",
    extensions: &["fbx"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec { target: ImportTarget::Mesh, options: &[], native_only: false, also_as: &[], also_takes: &[], reader: Some(&Reader) }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[PRESET, CUSTOM], scope: ExportScope::Bodies, lossless: false }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["fbx"],
    reply: "Fbx",
    label: "FBX",
    extension: "fbx",
    takes: &["fbx_custom", "fbx_preset", "hierarchy", "visible_only"],
    thumbnail: false,
    writer: &FromDesign("fbx (its looks come from the design; use file.export)"),
    cadmpeg: None,
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, _options: &ReadOptions) -> Result<Imported> {
        let scene = scene_files::read_fbx(file.bytes, file.path, file.load)?;
        let import = scene_files::import(scene, file.path)?;
        Ok(Imported::Mesh(Box::new(MeshRead { import, y_up: Some(false), prepared: None })))
    }
}
