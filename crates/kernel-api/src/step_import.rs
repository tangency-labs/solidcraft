//! A kernel's own reader of STEP files ([`StepImporter`]). The router asks the kernel a design runs on
//! for it ([`crate::HeldKernel::step_importer`]) and hands it the file's text ([`StepSource`]); it
//! gives the same import every reader gives ([`StepImport`]), its bodies held by the kernel. So no
//! other kernel reads the file for it, and no body crosses from one to the other.

use std::sync::Arc;

use crate::import::{ImportCheckRun, ImportIssue, StepImport, StepNode};
use crate::{BackendError, HeldBody, StepReadMode};

/// The STEP text to read, and what of it.
#[derive(Clone, Copy, Debug)]
pub struct StepSource<'a> {
    pub text: &'a str,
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
/// [`BackendError::Stopped`].
pub trait StepImporter: Send + Sync {
    /// The import of `source`. An [`crate::ImportedBody::face_origin`] goes by the body's faces as
    /// [`HeldBody::topology`] lists them, and so does `face_numbers`.
    ///
    /// # Errors
    /// The file can't be read at all, or the work was stopped. A part that can't be read is no error:
    /// the report names it and the others come in.
    fn read(&self, source: &StepSource<'_>) -> Result<HeldImport, BackendError>;
}

/// An import whose bodies its kernel holds.
pub type HeldImport = StepImport<Arc<dyn HeldBody>, CheckedInRead>;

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
