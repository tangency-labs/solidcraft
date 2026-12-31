//! A format added in one place shows up everywhere: two made-up formats, each a row and a reader,
//! that only this file knows.

use std::cell::Cell;

use super::*;
use crate::{IoError, MeshObject, Result};
use cad_values::Vec3;

thread_local!(static ADDED: Cell<&'static [&'static FormatSpec]> = const { Cell::new(&[]) });

/// The rows this thread's test added.
pub(super) fn added() -> impl Iterator<Item = &'static FormatSpec> {
    ADDED.with(Cell::get).iter().copied()
}

/// Run `test` with `rows` registered.
fn with(rows: &'static [&'static FormatSpec], test: impl FnOnce()) {
    ADDED.with(|a| a.set(rows));
    test();
    ADDED.with(|a| a.set(&[]));
}

const fn mesh_row(id: &'static str, label: &'static str, reader: &'static dyn FormatReader) -> FormatSpec {
    FormatSpec {
        id,
        label,
        extensions: &["tri"],
        role: Role::Artifact,
        writes: &[],
        import: Some(ImportSpec {
            target: ImportTarget::Mesh,
            options: &[],
            native_only: false,
            also_as: &[],
            also_takes: &["units"],
            reader: Some(reader),
        }),
        export: None,
    }
}

static TRIANGLES: FormatSpec = mesh_row("tri", "Triangles", &Triangles("tri1"));
static OTHER: FormatSpec = mesh_row("tri-other", "Other Triangles", &Triangles("tri2"));

/// A word that says whose file it is, then the size of a tetrahedron.
struct Triangles(&'static str);

impl FormatReader for Triangles {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let text = std::str::from_utf8(file.bytes).map_err(|e| IoError::Invalid(e.to_string()))?;
        let size: f64 = text.split_whitespace().nth(1).and_then(|n| n.parse().ok()).ok_or_else(|| IoError::Invalid("no size".into()))?;
        let positions = [[0.0, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0], [0.0, 0.0, size]].map(|[x, y, z]| Vec3::new(x, y, z)).to_vec();
        let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let object = MeshObject { name: self.0.into(), positions, triangles, ..Default::default() };
        crate::mesh_objects_read(vec![object], Vec::new(), file.path, options.mm_per_unit, false)
    }

    fn detects(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(self.0.as_bytes())
    }
}

/// How far the mesh reaches along X, and its body's name.
fn reach(read: &crate::MeshFeature) -> (f64, String) {
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.kind else { panic!("a mesh import") };
    (meshes[0].positions.iter().step_by(3).copied().fold(0.0, f64::max), read.body_names[0].clone())
}

#[test]
fn one_row_adds_a_format_to_every_list_and_every_way_in() {
    assert!(!crate::is_mesh_path("a.tri") && !open_extensions(true).contains(&"tri"));
    static ROWS: &[&FormatSpec] = &[&TRIANGLES];
    with(ROWS, || {
        assert!(crate::is_mesh_path("a.TRI") && !crate::is_step_path("a.tri"));
        assert_eq!(import_for_path("a.tri").map(|f| f.id), Some("tri"));
        assert!(open_extensions(true).contains(&"tri") && import_extensions(true).contains(&"tri"));
        assert!(import_filters(true).iter().any(|(_, exts)| exts.contains(&"tri")));
        assert!(takes("a.tri", "units") && !takes("a.tri", "up"));
        assert_eq!(reach(&crate::mesh_import_feature(b"tri1 2", "a.tri").unwrap()), (2.0, "tri1".into()));
        assert_eq!(reach(&crate::mesh_import_feature_in(b"tri1 2", "a.tri", 25.4).unwrap()).0, 50.8, "2 inches");
    });
    assert!(!crate::is_mesh_path("a.tri"));
}

#[test]
fn formats_that_share_an_extension_are_told_apart_by_content() {
    static ROWS: &[&FormatSpec] = &[&TRIANGLES, &OTHER];
    with(ROWS, || {
        assert_eq!(reach(&crate::mesh_import_feature(b"tri1 1", "a.tri").unwrap()).1, "tri1");
        assert_eq!(reach(&crate::mesh_import_feature(b"tri2 1", "a.tri").unwrap()).1, "tri2");
        let refused = crate::mesh_import_feature(b"else 1", "dir/a.tri").err().map(|e| e.to_string());
        assert_eq!(refused.as_deref(), Some("a.tri: not a Triangles or Other Triangles file, though it is named like one"));
    });
}

/// What a file becomes is decided by its extension before it is read, so formats that share one
/// become the same thing.
#[test]
fn formats_that_share_an_extension_become_the_same_thing() {
    for a in FORMATS.iter().filter(|f| f.import.is_some()) {
        for b in FORMATS.iter().filter(|f| f.import.is_some() && f.extensions.iter().any(|e| a.extensions.contains(e))) {
            assert_eq!(a.import.as_ref().map(|i| i.target), b.import.as_ref().map(|i| i.target), "{} and {}", a.id, b.id);
        }
    }
}

/// A row read here names its reader; the others are read by a command of their own.
#[test]
fn rows_name_their_readers() {
    for f in FORMATS {
        let Some(import) = f.import.as_ref() else { continue };
        let own_command = matches!(import.target, ImportTarget::Design | ImportTarget::Drawing | ImportTarget::Kicad | ImportTarget::Sketch);
        assert_eq!(import.reader.is_none(), own_command, "{}", f.id);
    }
}

/// Writes how many bodies it is given.
struct Count;

impl FormatWriter for Count {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        Ok((what.selected()?.len().to_string().into_bytes(), Vec::new()))
    }
}

static COUNT: WriteKind = WriteKind {
    names: &["cnt"],
    reply: "Count",
    label: "Count",
    extension: "cnt",
    takes: &["flat_faces"],
    thumbnail: false,
    writer: &Count,
    cadmpeg: None,
};
static COUNTS: FormatSpec =
    FormatSpec { id: "cnt", label: "Count", extensions: &["cnt"], role: Role::Artifact, writes: &[&COUNT], import: None, export: None };

#[test]
fn one_row_adds_a_format_to_the_way_out() {
    use crate::Format;
    assert!(Format::from_name("a.cnt").is_err());
    static ROWS: &[&FormatSpec] = &[&COUNTS];
    with(ROWS, || {
        let format = Format::from_name("dir/a.CNT").unwrap();
        assert_eq!(format!("{format:?}"), "Count");
        assert!(format.takes("flat_faces") && !format.takes("physics") && !format.only_by_cadmpeg());
        // An empty model has no body to write, whatever the format.
        let empty = solidcraft_doc::ModelState::default();
        assert!(matches!(crate::export(&empty, &[], format, "a"), Err(IoError::Empty)));
    });
}

/// Every name a caller can give means one kind of file, whichever row it stands in.
#[test]
fn a_name_means_one_kind_of_file() {
    let mut seen = std::collections::HashMap::new();
    for kind in FORMATS.iter().flat_map(|f| f.writes) {
        for name in kind.names {
            assert_eq!(seen.insert(*name, kind.reply), None, "{name}");
            assert_eq!(name.to_ascii_lowercase(), *name);
        }
    }
    let mut kinds: std::collections::BTreeMap<_, Vec<_>> = std::collections::BTreeMap::new();
    seen.into_iter().for_each(|(name, reply)| kinds.entry(reply).or_default().push(name));
    kinds.values_mut().for_each(|names| names.sort_unstable());
    let kinds: Vec<String> = kinds.into_iter().map(|(reply, names)| format!("{reply}: {}", names.join(" "))).collect();
    assert_eq!(
        kinds,
        [
            "Design: json sc scasm scprt solidcraft",
            "FreeCad: fcstd",
            "Glb: glb",
            "Iges: iges igs",
            "Mjcf: mjcf",
            "Obj: obj",
            "Osd: osd",
            "Rhino: 3dm",
            "Scad: scad",
            "Sdf: sdf",
            "Step: step step.gz stepz stp stp.gz stpz",
            "StlAscii: stl-ascii stla",
            "StlBinary: stl",
            "ThreeMf: 3mf",
            "ThreeMfTagged: 3mf-tagged",
            "Urdf: urdf",
            "Usd: usd usda usdc usdz",
        ]
    );
}
