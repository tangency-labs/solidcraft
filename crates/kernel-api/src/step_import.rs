//! A kernel's own reader of STEP files ([`StepImporter`]), beside the kernel and no part of it: the program
//! registers it under the kernel's name ([`register_step_importer`]). The router asks the reader of the
//! kernel a design runs on ([`step_importer_of`]) and hands it the file's text ([`StepSource`]); it gives
//! the same import every reader gives ([`StepImport`]), its bodies held by the kernel. So no other kernel
//! reads the file for it, and no body crosses from one to the other.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use crate::import::{ImportCheckRun, ImportIssue, StepImport, StepNode};
use crate::look::Paint;
use crate::{BackendError, BackendId, HeldBody, StepReadMode, Vec3};

/// Where a STEP text comes from. Always UTF-8: SolidCraft decodes a file in another encoding first.
pub trait StepSource: Sync {
    /// Its length in bytes.
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fills `into` from the byte `offset` on, and says how many bytes there were: fewer than asked only
    /// at the end of the text.
    ///
    /// # Errors
    /// The text can't be read there. The import ends with that error, never as one of a shorter file.
    fn read_at(&self, offset: u64, into: &mut [u8]) -> std::io::Result<usize>;

    /// The whole text, where it is in memory anyway.
    fn whole(&self) -> Option<&str> {
        None
    }
}

impl StepSource for &str {
    fn len(&self) -> u64 {
        str::len(self) as u64
    }

    fn read_at(&self, offset: u64, into: &mut [u8]) -> std::io::Result<usize> {
        let rest = usize::try_from(offset).ok().and_then(|at| self.as_bytes().get(at..)).unwrap_or_default();
        let read = rest.len().min(into.len());
        into.iter_mut().zip(rest).for_each(|(to, from)| *to = *from);
        Ok(read)
    }

    fn whole(&self) -> Option<&str> {
        Some(self)
    }
}

/// The whole text of `source`, for a reader that needs all of it at once.
///
/// # Errors
/// The text can't be read, ends early or is no UTF-8.
pub fn whole_text(source: &dyn StepSource) -> Result<Cow<'_, str>, BackendError> {
    if let Some(text) = source.whole() {
        return Ok(Cow::Borrowed(text));
    }
    let failed = |why: String| BackendError::Failed(format!("the STEP text can't be read: {why}"));
    let mut text = Vec::new();
    let mut piece = vec![0; 1 << 16];
    while (text.len() as u64) < source.len() {
        let read = source.read_at(text.len() as u64, &mut piece).map_err(|e| failed(e.to_string()))?;
        match piece.get(..read) {
            Some(read) if !read.is_empty() => text.extend_from_slice(read),
            _ => return Err(failed("it ends early".into())),
        }
    }
    String::from_utf8(text).map(Cow::Owned).map_err(|e| failed(e.to_string()))
}

/// What of a STEP text to read, and how.
#[derive(Clone, Copy, Debug)]
pub struct StepRead<'a> {
    /// Only this body of the file, counted over every place the file puts a body, one that can't be
    /// read included.
    pub body_index: Option<usize>,
    /// What a design that keeps the text took for bodies and units when it was made.
    pub mode: StepReadMode,
    /// The product tree such a design kept: of a part the file gives in several shapes, the ones it
    /// names ([`StepNode::items`]) are read, whatever a new import would choose. An empty list is from
    /// before the tree was kept: every shape of such a part is read, each as a body. `None` for a new
    /// import, and first for a design's too: the tree comes only where that reading chose other shapes.
    pub kept: Option<&'a [StepNode]>,
    /// Parts with defects may be healed, as the person's settings say.
    pub heal: bool,
    /// At most so many threads.
    pub workers: usize,
}

/// Reads STEP files into bodies of its kernel.
///
/// What it checks and heals it does while it reads, and says in the import's `report` and `warnings`;
/// nothing runs on after it. A long read asks [`crate::watch::cancelled`] and ends with
/// [`BackendError::Cancelled`].
pub trait StepImporter: Send + Sync {
    /// The import of `source`. An [`crate::ImportedBody::face_origin`] goes by the body's faces as
    /// [`HeldBody::topology`] lists them, and so do `face_numbers` and the faces of [`ReadBody::paint`]. It
    /// is 0 for a face that is none of the file's, as a wall that closes a body.
    ///
    /// # Errors
    /// The file can't be read at all, or the work was stopped. A part that can't be read is no error:
    /// the report names it and the others come in.
    fn read(&self, source: &dyn StepSource, how: &StepRead<'_>) -> Result<HeldImport, BackendError>;
}

static READERS: RwLock<BTreeMap<&'static str, Arc<dyn StepImporter>>> = RwLock::new(BTreeMap::new());

/// Makes `reader` the one designs on `kernel` read STEP files with. The program does this for each kernel
/// it has a reader for, where it puts its kernels together.
pub fn register_step_importer(kernel: BackendId, reader: Arc<dyn StepImporter>) {
    READERS.write().unwrap_or_else(PoisonError::into_inner).insert(kernel.0, reader);
}

/// The reader registered for `kernel`. A design that runs on a kernel with none can't take a STEP file.
pub fn step_importer_of(kernel: BackendId) -> Option<Arc<dyn StepImporter>> {
    READERS.read().unwrap_or_else(PoisonError::into_inner).get(kernel.0).cloned()
}

/// A body a kernel's reader made. Its colour is the import's own ([`crate::ImportedBody::color`]).
#[derive(Clone, Debug)]
pub struct ReadBody {
    pub form: ReadForm,
    /// Its opacity, the colours of single faces and the colour's name, where the file gives any.
    pub paint: Option<Paint>,
}

#[derive(Clone, Debug)]
pub enum ReadForm {
    Held(Arc<dyn HeldBody>),
    /// A part the file gives as triangles only: no kernel holds it, and it has no faces of the file.
    Mesh {
        points: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
    },
}

impl From<Arc<dyn HeldBody>> for ReadBody {
    fn from(body: Arc<dyn HeldBody>) -> ReadBody {
        ReadBody { form: ReadForm::Held(body), paint: None }
    }
}

/// An import by a kernel's own reader.
pub type HeldImport = StepImport<ReadBody, CheckedInRead>;

/// The check of an import's parts by a kernel that checks them while it reads: nothing is still to come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckedInRead;

impl ImportCheckRun for CheckedInRead {
    fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        Some(Arc::default())
    }

    fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        self.issues()
    }

    fn is_running(&self) -> bool {
        false
    }
}

impl<B, C> StepImport<B, C> {
    /// This import with each body as `body` makes it and `checks` for its checks: everything else the
    /// file says stays.
    ///
    /// # Errors
    /// The first body `body` does not make.
    pub fn with_bodies<D, F, E>(self, checks: F, mut body: impl FnMut(B) -> Result<D, E>) -> Result<StepImport<D, F>, E> {
        let bodies = self.bodies.into_iter().map(|b| {
            Ok(crate::ImportedBody {
                body: body(b.body)?,
                source_item: b.source_item,
                face_origin: b.face_origin,
                face_numbers: b.face_numbers,
                name: b.name,
                common_face_name: b.common_face_name,
                color: b.color,
                path: b.path,
                instance: b.instance,
                closed: b.closed,
                file_faces: b.file_faces,
                refused: b.refused,
                hidden: b.hidden,
                layer: b.layer,
                material: b.material,
            })
        });
        Ok(StepImport {
            bodies: bodies.collect::<Result<_, E>>()?,
            tree: self.tree,
            warnings: self.warnings,
            report: crate::ImportReport {
                parts: self.report.parts,
                solids: self.report.solids,
                issues: self.report.issues,
                single_root: self.report.single_root,
                split_edges: self.report.split_edges,
                checks,
            },
            representations: self.representations,
            step_tasks: self.step_tasks,
            schema: self.schema,
            system: self.system,
            preprocessor: self.preprocessor,
            description: self.description,
            author: self.author,
            organization: self.organization,
            authors: self.authors,
            organizations: self.organizations,
            file_name: self.file_name,
            time_stamp: self.time_stamp,
            authorization: self.authorization,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text given in pieces of at most seven bytes, `cut` bytes shorter than it says.
    struct Pieces(&'static str, usize);

    impl StepSource for Pieces {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, into: &mut [u8]) -> std::io::Result<usize> {
            let most = into.len().min(7);
            (&self.0[..self.0.len() - self.1]).read_at(offset, &mut into[..most])
        }
    }

    /// A text read in pieces is the text. One that ends before its length is an error, not a shorter file.
    #[test]
    fn a_text_in_pieces_is_read_whole_or_not_at_all() {
        let text = "ISO-10303-21; caf\u{e9} and a longer line";
        assert_eq!(whole_text(&Pieces(text, 0)).unwrap(), text);
        assert!(matches!(whole_text(&text).unwrap(), Cow::Borrowed(whole) if whole == text));
        assert!(whole_text(&Pieces(text, 3)).unwrap_err().to_string().contains("ends early"));
        assert_eq!(text.read_at(1000, &mut [0; 4]).unwrap(), 0);
    }
}
