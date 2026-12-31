//! How a file of a registered format is written: the one trait every writer implements, and the
//! [`Format`] a caller names it by. A row lists its kinds of file ([`super::FormatSpec::writes`]);
//! a kind says what it is called, which export parameters it takes, and what writes it.

use solidcraft_doc::{Metadata, ModelBody, ModelState};
use solidcraft_kernel::CurveSet;

use crate::{IoError, MeshOptions, PartsAs, Result};

/// Writes the files of one kind. Its row in [`super::FORMATS`] names it; nothing else has to.
pub trait FormatWriter: Sync {
    /// The file of `what`'s bodies, and what it could not carry or the mesh fell short of.
    ///
    /// # Errors
    /// Why the file can't be written, in words for its user.
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)>;
}

/// What an export asks of a writer. A writer takes from it what its format has a place for.
pub struct WriteRequest<'a> {
    pub state: &'a ModelState,
    /// The bodies to write, by name: all when empty.
    pub bodies: &'a [String],
    /// The curves of sketches to write beside the bodies, in the coordinates of the bodies. Only a
    /// format that takes `sketch_curves` is given any.
    pub curves: &'a [CurveSet],
    /// Objects of several bodies: a name, and the names of its bodies.
    pub parts: &'a [(String, Vec<String>)],
    pub parts_as: PartsAs,
    /// The name the file gives what it holds.
    pub name: &'a str,
    pub meta: &'a Metadata,
    pub quality: MeshOptions,
    /// A PNG of the bodies.
    pub thumbnail: Option<&'a [u8]>,
}

impl<'a> WriteRequest<'a> {
    /// The bodies asked for, in the model's order.
    ///
    /// # Errors
    /// There are none, and no curves to write instead.
    pub fn selected(&self) -> Result<Vec<&'a ModelBody>> {
        crate::selected_beside(self.state, self.bodies, self.curves)
    }

    /// Refuses mesh options for a file of exact shapes, rather than dropping them (#24520, #25950).
    ///
    /// # Errors
    /// A compact mesh of flat faces or a chord-only one of curved faces is asked for.
    pub fn exact_only(&self) -> Result<()> {
        let option = if self.quality.planar == solidcraft_kernel::PlanarFaces::Compact {
            "flat_faces: compact"
        } else if self.quality.curved == solidcraft_kernel::CurvedFaces::Chord {
            "curved_faces: chord"
        } else {
            return Ok(());
        };
        Err(IoError::Invalid(format!("`{option}` is for STL, 3MF and OBJ: STEP and IGES write exact geometry, not this mesh")))
    }
}

/// One kind of file a format is written as: STL is two, binary and text.
pub struct WriteKind {
    /// What a caller may name it, lower case: a path's extension, or a name only `format` takes.
    pub names: &'static [&'static str],
    /// What replies call it.
    pub reply: &'static str,
    /// English name of its program or standard, for messages.
    pub label: &'static str,
    /// The extension its files are given.
    pub extension: &'static str,
    /// The parameters of `file.export` it takes that not every format does.
    pub takes: &'static [&'static str],
    /// Whether the file has a place for a picture of the part.
    pub thumbnail: bool,
    pub writer: &'static dyn FormatWriter,
    /// How cadmpeg writes it, when it can.
    pub(crate) cadmpeg: Option<Cadmpeg>,
}

/// How cadmpeg writes a kind of file.
#[derive(Clone, Copy)]
pub(crate) enum Cadmpeg {
    As(solidcraft_cadmpeg::Format),
    /// STEP, which has a way of its own.
    Step,
}

/// A kind of file to export, as a caller named it.
#[derive(Clone, Copy)]
pub struct Format(&'static WriteKind);

impl Format {
    pub const STL_BINARY: Format = Format(&super::stl::BINARY);
    pub const STL_ASCII: Format = Format(&super::stl::ASCII);
    pub const OBJ: Format = Format(&super::obj::KIND);
    pub const STEP: Format = Format(&super::step::KIND);
    pub const IGES: Format = Format(&super::iges::KIND);
    pub const THREE_MF: Format = Format(&super::threemf::KIND);
    /// 3MF whose triangles carry their B-rep face, at full precision, for meshing and analysis
    /// tools (docs/formats/3mf-face-tags.md). Chosen by name only; a `.3mf` path alone means
    /// [`Format::THREE_MF`].
    pub const THREE_MF_TAGGED: Format = Format(&super::threemf::TAGGED_KIND);
    pub const DESIGN: Format = Format(&super::DESIGN_KIND);
    pub const URDF: Format = Format(&super::URDF_KIND);
    pub const GLB: Format = Format(&super::GLB_KIND);
    pub const SDF: Format = Format(&super::SDF_KIND);
    pub const MJCF: Format = Format(&super::MJCF_KIND);
    pub const SCAD: Format = Format(&super::SCAD_KIND);
    pub const USD: Format = Format(&super::usd::KIND);
    pub const RHINO: Format = Format(&super::rhino::KIND);
    /// Named so that `file.export` can say why it is not written yet.
    pub const FREECAD: Format = Format(&super::freecad::KIND);

    /// From a file name or extension (`part.stl`, `step`, `stp`…). A STEP file packed with GZip has
    /// both its endings (`part.step.gz`).
    ///
    /// # Errors
    /// No format is written under that name.
    pub fn from_name(name: &str) -> Result<Format> {
        let name = name.to_ascii_lowercase();
        let both = name.strip_suffix(".gz").map_or(&*name, |rest| if rest.contains('.') { rest } else { &name });
        let last = both.rsplit('.').next().unwrap_or(both);
        let ext = if both.len() < name.len() && matches!(last, "step" | "stp") {
            format!("{last}.gz")
        } else {
            name.rsplit('.').next().unwrap_or(&name).to_owned()
        };
        super::rows().flat_map(|f| f.writes).find(|k| k.names.contains(&ext.as_str())).map(|k| Format(k)).ok_or(IoError::Format(ext))
    }

    /// Whether an export of this kind takes the parameter `param` ([`WriteKind::takes`]).
    pub fn takes(self, param: &str) -> bool {
        self.0.takes.contains(&param)
    }

    /// Whether only cadmpeg writes it.
    pub fn only_by_cadmpeg(self) -> bool {
        self.0.cadmpeg.is_some() && !self.takes("writer")
    }

    /// Whether the file has a place for a picture of the part.
    pub fn has_thumbnail(self) -> bool {
        self.0.thumbnail
    }

    /// English name of its program or standard.
    pub fn label(self) -> &'static str {
        self.0.label
    }

    /// The extension its files are given.
    pub fn extension(self) -> &'static str {
        self.0.extension
    }

    pub(crate) fn cadmpeg(self) -> Option<Cadmpeg> {
        self.0.cadmpeg
    }

    pub(crate) fn write(self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        self.0.writer.write(what)
    }
}

impl PartialEq for Format {
    fn eq(&self, other: &Self) -> bool {
        self.0.reply == other.0.reply
    }
}

impl Eq for Format {}

/// As replies name it.
impl std::fmt::Debug for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.reply)
    }
}

/// A kind written from the whole design, not from its bodies alone, by the command that exports
/// it: asked for any other way, it says why not.
pub(super) struct FromDesign(pub &'static str);

impl FormatWriter for FromDesign {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        what.selected()?;
        Err(IoError::Format(self.0.into()))
    }
}
