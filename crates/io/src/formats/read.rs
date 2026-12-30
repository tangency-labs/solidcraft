//! How a file of a registered format is read: the one trait every reader implements, and the one
//! way in that calls it. Size limits, units and the choice between formats that share an extension
//! are settled here, so a reader holds only what is particular to its format.

use super::{FormatSpec, ImportTarget};
use crate::{CloudFile, GltfImport, IoError, Result, StepFeature, StepNames, StepReader, limits};

/// Reads the files of one format. Its row in [`super::FORMATS`] names it; nothing else has to.
pub trait FormatReader: Sync {
    /// Read `file` as `want`: the row's own target, or one of its [`super::ImportSpec::also_as`].
    /// The file is within the size limit and `options.mm_per_unit` is one the format takes.
    ///
    /// # Errors
    /// Why the file can't be read, in words for its user.
    fn read(&self, file: &mut SourceFile<'_>, want: ImportTarget, options: &ReadOptions) -> Result<Imported>;

    /// Whether `bytes` are this format's, by their content. Asked only where formats share an
    /// extension, so a format alone with its extensions need not answer.
    fn detects(&self, _bytes: &[u8]) -> bool {
        false
    }

    /// The unit the file's lengths are in when the caller names none, and its millimetres.
    fn unit(&self) -> (&'static str, f64) {
        ("mm", 1.0)
    }
}

/// A file being read.
pub struct SourceFile<'a> {
    pub bytes: &'a [u8],
    /// Its name, or its path where it has one.
    pub path: &'a str,
    /// Reads a file beside it that it names (a glTF file's buffers). The caller keeps this within
    /// the folders and the size it allows.
    pub load: crate::Loader<'a>,
}

/// What an import asks of a reader. A reader takes from it what applies to its format.
#[derive(Clone, Copy, Debug)]
pub struct ReadOptions {
    /// What the bodies of a CAD file are named after.
    pub names: StepNames,
    /// Which reader turns a CAD file's solids into bodies.
    pub reader: StepReader,
    /// Only this body occurrence of a STEP file.
    pub body_index: Option<usize>,
    /// What becomes of the shapes a FreeCAD file hides.
    pub hidden: crate::HiddenShapes,
    /// How a STEP file's text is read: as a new import, or as one an older design holds.
    pub step_mode: solidcraft_kernel::StepReadMode,
    /// Millimetres in one of the file's units, for a file that does not say its own.
    pub mm_per_unit: f64,
    /// Points kept from a scan.
    pub max_points: usize,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            names: StepNames::default(),
            reader: StepReader::default(),
            body_index: None,
            hidden: Default::default(),
            step_mode: solidcraft_kernel::StepReadMode::default(),
            mm_per_unit: 1.0,
            max_points: crate::DEFAULT_MAX_POINTS,
        }
    }
}

/// What a file was read into.
pub enum Imported {
    Brep(Box<BrepRead>),
    Mesh(Box<MeshRead>),
    PointCloud(Box<CloudFile>),
}

/// A CAD file read into an Import feature.
pub struct BrepRead {
    pub feature: StepFeature,
    /// Whether the file says its Y axis is up; `None` when its format can't say.
    pub y_up: Option<bool>,
    /// The shapes a FreeCAD file hides that were left out ([`ReadOptions::hidden`]).
    pub left_out: crate::LeftOut,
}

/// A mesh file read into a MeshImport feature, with its component tree and looks where it has them.
pub struct MeshRead {
    pub import: GltfImport,
    /// Whether the file's Y axis is up; `None` when its format can't say.
    pub y_up: Option<bool>,
    /// The bodies already built to check the file, for the first evaluation to use.
    pub prepared: Option<solidcraft_doc::PreparedMeshImport>,
}

/// Read a CAD file (`path` names it) into an Import feature.
///
/// # Errors
/// The file is too large, is of no format read this way, or its reader's reason.
pub fn read_brep(bytes: &[u8], path: &str, options: &ReadOptions) -> Result<BrepRead> {
    limits::check(limits::Kind::Step, bytes.len() as u64).map_err(IoError::Invalid)?;
    let row = choose(path, bytes, ImportTarget::Brep)?.ok_or_else(|| not_read_as(path, "a CAD file"))?;
    match read(row, &mut SourceFile { bytes, path, load: &mut no_files }, ImportTarget::Brep, options)? {
        Imported::Brep(read) => Ok(*read),
        _ => Err(not_read_as(path, "a CAD file")),
    }
}

/// Read a mesh file (`path` names it) into a MeshImport feature. `load` reads the files it names.
/// A file of no known extension is taken for 3MF.
///
/// # Errors
/// The unit is not one the format takes, the file is too large, or its reader's reason.
pub fn read_mesh(bytes: &[u8], path: &str, options: &ReadOptions, load: crate::Loader<'_>) -> Result<MeshRead> {
    if !options.mm_per_unit.is_finite() || options.mm_per_unit <= 0.0 {
        return Err(IoError::Invalid("the unit must be a positive number of millimetres".into()));
    }
    let row = choose(path, bytes, ImportTarget::Mesh)?.unwrap_or(&super::threemf::FORMAT);
    if options.mm_per_unit != 1.0 && !row.takes("units") {
        return Err(IoError::Invalid(format!("a {} file states its own units; a unit applies to STL, OBJ and PLY files", row.label)));
    }
    limits::check(limits::Kind::Step, bytes.len() as u64).map_err(IoError::Invalid)?;
    match read(row, &mut SourceFile { bytes, path, load }, ImportTarget::Mesh, options)? {
        Imported::Mesh(read) => Ok(*read),
        _ => Err(not_read_as(path, "a mesh")),
    }
}

/// Read a scan (`path` names it) into a point cloud. A PLY file is read as one whatever its name,
/// and a file of no known extension as lines of numbers.
///
/// # Errors
/// The file is too large, the scale is not positive, or its reader's reason.
pub fn read_cloud(bytes: &[u8], path: &str, options: &ReadOptions) -> Result<CloudFile> {
    limits::check(limits::Kind::PointCloud, bytes.len() as u64).map_err(IoError::Invalid)?;
    if !(options.mm_per_unit.is_finite() && options.mm_per_unit > 0.0 && options.mm_per_unit <= 1e6) {
        return Err(IoError::Invalid("the point cloud's scale must be positive".into()));
    }
    let row = if crate::ply::is_ply(bytes) {
        &super::ply::FORMAT
    } else {
        choose(path, bytes, ImportTarget::PointCloud)?.unwrap_or(&super::text_points::XYZ)
    };
    match read(row, &mut SourceFile { bytes, path, load: &mut no_files }, ImportTarget::PointCloud, options)? {
        Imported::PointCloud(read) => Ok(*read),
        _ => Err(not_read_as(path, "a point cloud")),
    }
}

fn read(row: &'static FormatSpec, file: &mut SourceFile<'_>, want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
    let reader = row.import.as_ref().and_then(|i| i.reader).ok_or_else(|| IoError::Invalid(format!("{} files are not read this way", row.label)))?;
    reader.read(file, want, options)
}

/// The row that reads `path` as `want`: the one with its extension, or, where several share it, the
/// one that knows `bytes` as its own. `None` when no row has the extension.
fn choose(path: &str, bytes: &[u8], want: ImportTarget) -> Result<Option<&'static FormatSpec>> {
    let Some(ext) = super::ext_of(path) else { return Ok(None) };
    let rows: Vec<&'static FormatSpec> = super::rows().filter(|f| f.extensions.contains(&ext.as_str()) && f.reads_as(want)).collect();
    if let [] | [_] = rows.as_slice() {
        return Ok(rows.first().copied());
    }
    let knows = |f: &&'static FormatSpec| f.import.as_ref().and_then(|i| i.reader).is_some_and(|r| r.detects(bytes));
    if let Some(row) = rows.iter().copied().find(knows) {
        return Ok(Some(row));
    }
    let tried: Vec<&str> = rows.iter().map(|f| f.label).collect();
    Err(IoError::Invalid(format!("{}: not a {} file, though it is named like one", file_name(path), tried.join(" or "))))
}

fn not_read_as(path: &str, what: &str) -> IoError {
    IoError::Invalid(format!("{}: SolidCraft does not read this file as {what}", file_name(path)))
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The [`SourceFile::load`] of a file read on its own.
fn no_files(name: &str) -> std::result::Result<Vec<u8>, String> {
    Err(format!("`{name}` can't be read here"))
}
