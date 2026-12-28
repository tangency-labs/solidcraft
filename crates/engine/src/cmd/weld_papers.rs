//! What the user keeps for their welds (#24180 W38, W72), read for the one weld the Weld panel is
//! filling in: the procedures that can be picked for it, where it is not as the one it names says, the
//! fillers, and the welder certificates that cover it. The same comparisons as `weld.procedure.check`,
//! `weld.library.check` and `weld.library.certificate.check` make for saved welds. Read only.
use super::weld_certificate::{compared, today};
use super::weld_cover::{in_design_unit, joined, part_of};
use super::weld_library::{Library, place, trouble};
use super::weld_procedure::kept;
use crate::Session;
use serde_json::Value;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::weld_certificate::WelderCertificate;
use solidcraft_doc::weld_cover::{Fit, Part, Point, worst};
use solidcraft_doc::weld_procedure::{Filler, KeptProcedure, WeldProcedure};
use solidcraft_doc::{Document, ModelState};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A procedure the weld can be given.
#[derive(Clone, Debug)]
pub struct ProcedureOffer {
    /// The copy the design holds of it once a weld takes it.
    pub own: KeptProcedure,
    /// It is the user's own and the design holds no copy of it, or the one it was before it changed.
    pub uncopied: bool,
    /// It is the design's, and the user's own of that number is another procedure.
    pub another: bool,
    /// How the weld stands to what it covers.
    pub points: Vec<Point>,
}

impl ProcedureOffer {
    /// Its number, the weld's `wps`.
    pub fn number(&self) -> &str {
        &self.own.procedure.number
    }
}

/// A welder's certificate against the weld. The welder is told by identity, never by name.
#[derive(Clone)]
pub struct CertificateOffer {
    /// The welder's identity or stamp.
    pub welder_id: String,
    /// The certificate's number.
    pub certificate_no: String,
    /// The last day it was valid, where that is past.
    pub expired: Option<String>,
    /// How the weld stands to what it covers.
    pub points: Vec<Point>,
}

impl std::fmt::Debug for CertificateOffer {
    /// Nothing of it: a problem report prints the open panel, and this is about people.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateOffer").finish_non_exhaustive()
    }
}

/// Everything kept, for one weld.
#[derive(Clone, Debug, Default)]
pub struct WeldPapers {
    /// The weld as it was compared.
    pub settings: WeldSettings,
    /// The user's own procedures and the design's, the best first: those that do not cover the weld are
    /// left out, but for the one it names; another process is no reason, for the one picked gives its own.
    /// Of a number in both, the design's counts, unless that copy came from the user's own, which was
    /// changed since.
    pub procedures: Vec<ProcedureOffer>,
    /// How many were left out.
    pub left_out: usize,
    /// The settings in which the weld is not as the procedure it names gives them.
    pub differs: Vec<&'static str>,
    /// The user's own fillers.
    pub fillers: Vec<Filler>,
    /// The user's own certificates, the valid ones that fit first.
    pub certificates: Vec<CertificateOffer>,
    /// Why the user's library could not be read.
    pub unread: Option<String>,
}

impl WeldPapers {
    /// Nothing is kept: nothing is to be told.
    pub fn is_empty(&self) -> bool {
        self.procedures.is_empty() && self.left_out == 0 && self.fillers.is_empty() && self.certificates.is_empty() && self.unread.is_none()
    }

    /// The procedure of this number.
    pub fn procedure(&self, number: &str) -> Option<&ProcedureOffer> {
        self.procedures.iter().find(|offer| offer.number() == number)
    }
}

/// What [`WeldPapers`] are read from, taken on the window thread: reading them opens a file and measures
/// parts, for a thread of its own.
pub struct WeldPapersPlan {
    doc: Arc<Document>,
    world: Option<Arc<ModelState>>,
    settings: WeldSettings,
    editing: Option<u64>,
    library: Option<PathBuf>,
}

/// Everything the user keeps, for the form in which they enter and change it. No `Debug`: it is about people.
#[derive(Clone)]
pub struct WeldLibraryHeld {
    /// Their procedures.
    pub procedures: Vec<WeldProcedure>,
    /// Their fillers.
    pub fillers: Vec<Filler>,
    /// Their welder certificates, names included.
    pub certificates: Vec<WelderCertificate>,
}

/// The library at `path`, or why it cannot be read: told in the window, which is seen in pictures, so
/// without the folder, which names the user.
fn shelf(path: &Path) -> Result<Library, String> {
    Library::load(path).map_err(|why| trouble(path.file_name().map_or(path, Path::new), why).to_string())
}

impl Session {
    /// The user's weld library as its file is now; an empty one until they enter something.
    pub fn weld_library_held(&self) -> Result<WeldLibraryHeld, String> {
        let Library { procedures, fillers, certificates, .. } = shelf(&place(self).map_err(|e| e.to_string())?)?;
        Ok(WeldLibraryHeld { procedures, fillers, certificates })
    }

    /// What kinds of papers the user's library has, cheap enough for every frame.
    pub fn weld_library_kinds(&self) -> super::weld_library::WeldLibraryKinds {
        super::weld_library::kinds(self)
    }

    /// Whether the user has a weld library: there is no file until they enter something.
    pub fn keeps_weld_library(&self) -> bool {
        place(self).is_ok_and(|path| path.symlink_metadata().is_ok())
    }

    /// Whether a weld procedure is entered, in the design or in the user's library: before that nothing says that a WPS
    /// is missing. One that cannot be read has none.
    pub(crate) fn has_weld_procedures(&self) -> bool {
        !self.doc.weld_procedures.is_empty() || self.weld_library_kinds().procedures
    }

    /// The papers of the weld `params`, weld.create's, stand for; why not where they are no weld yet.
    pub fn weld_papers_plan(&self, params: &Value) -> Result<WeldPapersPlan, String> {
        Ok(WeldPapersPlan {
            settings: self.weld_settings(params)?,
            doc: self.doc.clone(),
            world: self.world_state().ok(),
            editing: params.get("replace").and_then(Value::as_u64),
            library: place(self).ok(),
        })
    }
}

/// The bodies a weld's picks name.
fn picked(weld: &WeldSettings) -> BTreeSet<String> {
    weld.picks.values().flatten().filter_map(|pick| pick.body.clone()).collect()
}

impl WeldPapersPlan {
    /// The parts the weld joins: the ones picked, and of a saved weld on the same parts the ones its beads
    /// touch, as the view built them. Each as thick as where the weld joins it: a beam's web and flange differ.
    fn parts(&self) -> Vec<Part> {
        let mut names = picked(&self.settings);
        let saved = self.editing.and_then(|id| self.doc.welds.iter().find(|w| w.id == id));
        if let Some(saved) = saved.filter(|w| picked(&w.settings) == names) {
            names.extend(self.doc.weld_parts(saved));
        }
        let world = self.world.as_deref();
        names.iter().map(|name| joined(part_of(&self.doc, world, name), Some(&self.settings), world)).collect()
    }

    /// The papers, compared.
    pub fn read(self) -> WeldPapers {
        let loaded = match &self.library {
            Some(path) => shelf(path),
            None => Ok(Library::default()),
        };
        let (library, unread) = match loaded {
            Ok(library) => (library, None),
            Err(why) => (Library::default(), Some(why)),
        };
        let (doc, settings) = (&self.doc, &self.settings);
        let compares = !(doc.weld_procedures.is_empty() && library.procedures.is_empty() && library.certificates.is_empty());
        let parts = if compares { self.parts() } else { Vec::new() };

        let points = |own: &KeptProcedure| {
            let mut weld = settings.clone();
            // (picking it gives the weld its process, and a new weld has one from the start: being in
            // another is no reason to leave it out)
            if weld.wps.as_deref() != Some(own.procedure.number.as_str()) {
                weld.process = own.applied(settings).process;
            }
            in_design_unit(doc, own.procedure.cover.compare(&weld, &parts))
        };
        let mut procedures: Vec<ProcedureOffer> = Vec::new();
        for held in &doc.weld_procedures {
            let own = library.procedures.iter().find(|own| own.number == held.procedure.number && **own != held.procedure);
            // the user's own, changed since the design took its copy
            if own.is_some_and(|own| held.origin.is_some() && held.origin.as_ref() == library.origins.get(&own.number)) {
                continue;
            }
            procedures.push(ProcedureOffer { own: held.clone(), uncopied: false, another: own.is_some(), points: points(held) });
        }
        for own in &library.procedures {
            if !procedures.iter().any(|offer| offer.number() == own.number) {
                let (_, copy) = kept(doc, own, library.origins.get(&own.number).cloned());
                let points = points(&copy);
                procedures.push(ProcedureOffer { own: copy, uncopied: true, another: false, points });
            }
        }
        let all = procedures.len();
        procedures.retain(|offer| worst(&offer.points) != Fit::Outside || settings.wps.as_deref() == Some(offer.number()));
        procedures.sort_by_key(|offer| worst(&offer.points));

        let mut differs = Vec::new();
        if let Some(named) = procedures.iter().find(|offer| settings.wps.as_deref() == Some(offer.number())) {
            differs = named.own.differs(settings);
            // (a weld in the panel always has a process: one its procedure lists no more stays its own)
            if named.own.applied(settings).process.is_none() {
                differs.retain(|name| *name != "process");
            }
        }

        let on = today();
        let certificates = compared(&library.certificates, settings, &parts, &on).into_iter().map(|(expired, _, own, points)| CertificateOffer {
            welder_id: own.welder_id,
            certificate_no: own.certificate_no,
            expired: own.valid_until.filter(|_| expired),
            points: in_design_unit(doc, points),
        });
        WeldPapers {
            left_out: all - procedures.len(),
            procedures,
            differs,
            certificates: certificates.collect(),
            fillers: library.fillers,
            unread,
            settings: self.settings.clone(),
        }
    }
}

#[cfg(test)]
#[path = "weld_papers_tests.rs"]
mod tests;
