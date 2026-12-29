// Written for solidcorex. Apache-2.0.
//! A body record opened as a kernel body (research 86 §7.5, `IS3`).
//!
//! [`open`] builds the record ([`build`](crate::build)) and finishes the draft, so every entity
//! passes the kernel's structure and geometry checks or the record is refused. What happens to a
//! record that fails is the caller's [`Trust`]:
//!
//! - [`Trust::Exact`] refuses it, with the kernel's cause and the record entity it names
//!   ([`OpenCause::Finish`]).
//! - [`Trust::Heal`] decides once per failing entity (86 R22): a curve end or a use end
//!   standing off its vertex past the vertex's reach raises the vertex's accuracy to the gap
//!   measured, and a pcurve standing off its edge raises that use's bound (reported on its
//!   face, whose accuracy its uses' bounds are), [`Basis::Measured`] (a [`Raise`] with an
//!   [`AccuracyRaised`](WarningKind::AccuracyRaised) warning, as `scx-stitch` raises the
//!   entities it merges); an entity found off again by no more than its raise is refused. A
//!   closed shell the checks find turned inside out ([`OrientationCause::Inward`]: its faces
//!   enclose a volume of the wrong sign for its region) is reversed in place, each of its
//!   faces' two sides swapped, so every id stays, with a
//!   [`ShellReversed`](WarningKind::ShellReversed) warning on the shell; one found inward again
//!   is refused. A record whose
//!   structure fails (a shell its regions misplace, faces turned against their neighbours, a
//!   closed shell with an open edge) is built again as sheets ([`Layout::Sheets`]) and sewn by `scx-stitch`, which joins
//!   what lies within reach and orients a closed result by its certified volume sign
//!   ([`Want::Solid`] when the record has a solid region). What stitch cannot heal is refused
//!   with its cause ([`OpenCause::Stitch`]); nothing else is repaired (86 Q14).
//!
//! A body that opens as written but touches itself along a line saved as two copies, each
//! end a vertex of its own (the pin's two solids touching, #26967), has the copies joined
//! into one edge of four fins by [`join_touching`] (all or nothing, certified gaps only), so a
//! Boolean meeting it does not find two vertices within coincidence. A body with no such
//! copies is returned as it was built.
//!
//! Names are ids (86 R21): [`Opened::index`] is the id each record entity was built with, and
//! [`Opened::changes`] maps those ids through the heal (empty where nothing was stitched or
//! joined).

use core::fmt;
use std::borrow::Cow;
use std::sync::Arc;

use scx_brep::op::{Cx, Outcome, Proofs, Raise, Report, Warning, WarningKind};
use scx_brep::{
    Brep, Changes, Draft, EdgeId, Entity, FaceId, FinishCause, GeometryCause, OrientationCause,
    ShellId, Unfinished, VertexId,
};
use scx_num::cert::Recorded;
use scx_num::error::ErrorKind;
use scx_num::frame::Sense;
use scx_num::units::{Accuracy, Length};
use scx_stitch::{NoItems, StitchError, StitchReport, Want, join_touching, sew};

use crate::build::{BuildCause, BuildError, Built, FormFace, Index, Layout, Stored, build_as};
use crate::record::{Brep as Record, Site, StructureCause};

/// The ids each record entity was built with: [`Index`], read back both ways.
pub type RecordIndex = Index;

impl Index {
    /// The record position of the face `id`, if the record has one there.
    #[must_use]
    pub fn face_of(&self, id: FaceId) -> Option<u32> {
        position(&self.faces, &id)
    }

    /// The record position of the edge `id`; `None` for a collapsed edge the build added.
    #[must_use]
    pub fn edge_of(&self, id: EdgeId) -> Option<u32> {
        position(&self.edges, &id)
    }

    /// The record position of the vertex `id`.
    #[must_use]
    pub fn vertex_of(&self, id: VertexId) -> Option<u32> {
        position(&self.vertices, &id)
    }

    /// The record entity a kernel entity of the build is, as a site.
    #[must_use]
    pub fn site_of(&self, e: Entity) -> Option<Site> {
        match e {
            Entity::Face(f) => self.face_of(f).map(Site::Face),
            Entity::Edge(x) => self.edge_of(x).map(Site::Edge),
            Entity::Vertex(v) => self.vertex_of(v).map(Site::Vertex),
            _ => None,
        }
    }
}

fn position<T: PartialEq>(list: &[T], id: &T) -> Option<u32> {
    list.iter()
        .position(|x| x == id)
        .and_then(|i| u32::try_from(i).ok())
}

/// How far a record is believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Every entity must pass the kernel's checks as written; a record that fails is refused.
    Exact,
    /// A failing entity is healed where a recorded raise or `scx-stitch` heals it, and refused
    /// otherwise (see the [module](self)).
    Heal,
}

/// A record opened.
#[derive(Debug)]
pub struct Opened {
    /// The body, finished.
    pub body: Brep,
    /// The id each record entity was built with.
    pub index: RecordIndex,
    /// The build's ids mapped to the body's: empty unless the body was stitched, when it is
    /// the stitch's changes (faces, edges and vertices; regions and shells are the stitch's
    /// own), or had copies of a self-touching line joined
    /// ([`join_touching`](scx_stitch::join_touching), each copy and end vertex absorbed into
    /// the one kept, with a [`Coincident`](WarningKind::Coincident) warning on each kept).
    pub changes: Changes,
    /// The raises the heal made (by the build's ids, before any stitch), the stitch's own,
    /// their warnings, and the work.
    pub report: Report<NoItems>,
    /// What the stitch joined, cut and left, where the body was stitched.
    pub stitched: Option<StitchReport>,
    /// The faces whose geometry is their form.
    pub forms: Vec<FormFace>,
    /// The faces (positions in the record) whose side proof left a piece unread, with what
    /// it owes ([`crate::build::Built::owed`]).
    pub owed: Vec<(u32, scx_num::cert::Owed)>,
    /// The definitions kept as data.
    pub stored: Vec<Stored>,
    /// Each use the fitter wrote a pcurve for, with its face's position in the record.
    pub fitted: Vec<(u32, scx_brep::FittedUse)>,
    /// The faces (positions in the record) an open shell uses backward, turned over to the
    /// record's side ([`crate::build::Built::turned`]); empty where the body was stitched.
    pub turned: Vec<u32>,
}

impl Outcome for Opened {
    fn body(&self) -> &Brep {
        &self.body
    }

    /// Made from nothing: every entity new ([`Changes::made`]).
    fn changes(&self) -> Cow<'_, Changes> {
        Cow::Owned(Changes::made(&self.body))
    }

    fn warnings(&self) -> Cow<'_, [Warning]> {
        Cow::Borrowed(&self.report.warnings)
    }

    fn into_body(self) -> Brep {
        self.body
    }
}

/// A record that did not open: the entity, where one is named, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenError {
    /// The record entity, by position, where the cause names one the record has.
    pub site: Option<Site>,
    /// Why.
    pub cause: OpenCause,
}

impl OpenError {
    /// What the caller does next: the cause's kind.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.cause.kind()
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.cause.name()
    }
}

impl From<BuildError> for OpenError {
    fn from(e: BuildError) -> Self {
        Self {
            site: Some(e.site),
            cause: OpenCause::Build(e.cause),
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.site {
            Some(s) => write!(f, "body record did not open at {s}: {}", self.cause),
            None => write!(f, "body record did not open: {}", self.cause),
        }
    }
}

impl std::error::Error for OpenError {}

/// Why a record did not open.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum OpenCause {
    /// The record did not build ([`BuildCause`]).
    Build(BuildCause),
    /// The draft failed the kernel's checks: as written ([`Trust::Exact`]), or past what a
    /// heal does ([`Trust::Heal`]: an entity off again by no more than its raise, or a cause no raise
    /// answers). Its ids are the build's.
    Finish(FinishCause),
    /// The stitch of a heal refused or could not finish.
    Stitch(StitchError),
}

impl OpenCause {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::Build(c) => c.kind(),
            Self::Finish(c) => c.kind(),
            Self::Stitch(e) => e.kind(),
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Build(c) => c.name(),
            Self::Finish(c) => c.name(),
            Self::Stitch(e) => e.name(),
        }
    }
}

impl fmt::Display for OpenCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(c) => c.fmt(f),
            Self::Finish(c) => write!(f, "{c}"),
            Self::Stitch(e) => write!(f, "stitch: {e}"),
        }
    }
}

/// The record opened as `trust` says, under `cx`'s document, budget and stop.
///
/// # Errors
///
/// [`OpenError`]: the record did not build ([`OpenCause::Build`]), failed the checks past what
/// `trust` allows ([`OpenCause::Finish`]), or its heal's stitch refused
/// ([`OpenCause::Stitch`]). Running out of budget is the build's or the stitch's
/// `Exhausted`, a set stop their `Cancelled`.
pub fn open(record: &Record, trust: Trust, cx: &mut Cx<'_>) -> Result<Opened, OpenError> {
    let doc = *cx.doc;
    let mut budget = cx.budget();
    let heal = trust == Trust::Heal;
    // The writer's proofs (PF2828): `cx`'s under Exact, where a kept trim's gap is a bound
    // only and a `PastReach` refusal is proved either way ([`build_as`]); Prove under a heal,
    // which repairs where a gap is found past its tube, a decision on the gap itself.
    let proofs = if heal {
        Proofs::Prove
    } else {
        cx.settings.proofs
    };
    let mut raised = Vec::new();
    let mut reversed = Vec::new();
    let refuse = |index: &Index, cause: FinishCause| OpenError {
        site: site(index, &cause),
        cause: OpenCause::Finish(cause),
    };
    // As written; `None` sends a heal to the sheets build: a shell its regions misplace, or a
    // structure the checks refuse.
    let exact = match build_as(
        record,
        Layout::Record,
        trust,
        proofs,
        &doc,
        &mut budget,
        cx.stop,
    ) {
        Ok(built) => {
            let Built {
                draft,
                index,
                forms,
                owed,
                stored,
                fitted,
                raised: built_raised,
                turned,
            } = built;
            raised.extend(built_raised);
            match settle(draft, trust, doc, &mut raised, &mut reversed) {
                Ok(body) => Some((body, index, forms, owed, stored, fitted, turned)),
                Err(FinishCause::Structure(_)) if heal => None,
                Err(cause) => return Err(refuse(&index, cause)),
            }
        }
        Err(e)
            if heal
                && matches!(
                    e.cause,
                    BuildCause::Structure(StructureCause::ShellRegions { .. })
                ) =>
        {
            None
        }
        Err(e) => return Err(e.into()),
    };
    let (body, index, forms, owed, stored, fitted, turned, changes, stitched, mut report) =
        if let Some((body, index, forms, owed, stored, fitted, turned)) = exact {
            // Copies of one line where the body touches itself, each end a vertex of its
            // own (the pin's saved self-touch, #26967), are one edge of four fins: the
            // join is made here, once, so that operands are finished bodies.
            let touching = join_touching(&body, cx).map_err(|e| OpenError {
                site: None,
                cause: OpenCause::Stitch(e),
            })?;
            let (body, changes, report) = match touching {
                Some(t) => (t.done.body, t.done.changes, t.done.report),
                None => (body, Changes::default(), Report::empty(0)),
            };
            (
                body, index, forms, owed, stored, fitted, turned, changes, None, report,
            )
        } else {
            // Built again as sheets, stitched and oriented. The ids are the same in both
            // layouts.
            raised.clear();
            reversed.clear();
            let Built {
                draft,
                index,
                forms,
                owed,
                stored,
                fitted,
                raised: built_raised,
                turned: _,
            } = build_as(
                record,
                Layout::Sheets,
                trust,
                proofs,
                &doc,
                &mut budget,
                cx.stop,
            )?;
            raised.extend(built_raised);
            let body = settle(draft, trust, doc, &mut raised, &mut reversed)
                .map_err(|c| refuse(&index, c))?;
            let want = if record.regions.iter().skip(1).any(|r| !r.void) {
                Want::Solid
            } else {
                Want::Sheets
            };
            let sewn = sew(&body, want, cx).map_err(|e| OpenError {
                site: None,
                cause: OpenCause::Stitch(e),
            })?;
            (
                sewn.done.body,
                index,
                forms,
                owed,
                stored,
                fitted,
                Vec::new(),
                sewn.done.changes,
                Some(sewn.report),
                sewn.done.report,
            )
        };
    report.work = report.work.saturating_add(budget.used());
    for r in raised {
        report.warnings.push(Warning {
            entity: r.entity,
            kind: WarningKind::AccuracyRaised,
        });
        report.raised.push(r);
    }
    report
        .warnings
        .extend(reversed.into_iter().map(|shell| Warning {
            entity: Entity::Shell(shell),
            kind: WarningKind::ShellReversed,
        }));
    // every Sampled or Decided record the opened body holds is warned of (row PF3740)
    report.warnings = scx_brep::op::marked(core::mem::take(&mut report.warnings), &body);
    report.warnings.dedup();
    report.raised.sort_by_key(|r| r.entity);
    Ok(Opened {
        body,
        index,
        changes,
        report,
        stitched,
        forms,
        owed,
        stored,
        fitted,
        turned,
    })
}

/// What a gap leaves off: a vertex, or one use of an edge in a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Off {
    Vertex(VertexId),
    Use(FaceId, EdgeId, Sense),
}

/// How often one vertex or use is raised: the checks sample a use at 9 points, each raise is
/// to a larger gap than the last, so a well-behaved heal stops well inside this.
const RAISES: u32 = 16;

/// The draft finished; under [`Trust::Heal`], each vertex or use a gap leaves off raised to
/// the gap and the draft finished again. A raise covers the sample the checks met first; one
/// found off again further along, by more, is raised again (at most [`RAISES`] times), and one
/// off again by no more than its raise is refused. A closed shell found inward is reversed in
/// place ([`reverse`]) and pushed to `reversed`; one found inward again is refused.
fn settle(
    mut draft: Draft,
    trust: Trust,
    doc: scx_brep::Document,
    raised: &mut Vec<Raise>,
    reversed: &mut Vec<ShellId>,
) -> Result<Brep, FinishCause> {
    // Each target raised, its raise's index in `raised`, its gap and how often: a vertex the
    // build raised for a curve end off it (`raise_ends`) is one raised already.
    let mut done: Vec<(Off, usize, f64, u32)> = raised
        .iter()
        .enumerate()
        .filter_map(|(i, r)| match r.entity {
            Entity::Vertex(v) => Some((Off::Vertex(v), i, r.after.length().mm(), 1)),
            _ => None,
        })
        .collect();
    loop {
        let u = match draft.finish(&doc) {
            Ok((body, _)) => return Ok(body),
            Err(u) => u,
        };
        let Unfinished { draft: d, cause } = *u;
        draft = d;
        if trust == Trust::Exact {
            return Err(cause);
        }
        if let FinishCause::Orientation(OrientationCause::Inward { shell, .. }) = cause {
            if reversed.contains(&shell) {
                return Err(cause);
            }
            reverse(&mut draft, shell);
            reversed.push(shell);
            continue;
        }
        let Some((target, gap)) = off(&cause) else {
            return Err(cause);
        };
        let again = done.iter().position(|d| d.0 == target);
        if let Some(i) = again
            && done
                .get(i)
                .is_none_or(|d| gap.is_nan() || gap <= d.2 || d.3 >= RAISES)
        {
            return Err(cause);
        }
        let Some(after) = Recorded::measured(Length::from_mm(gap)).map(Arc::new) else {
            return Err(cause);
        };
        let acc = after.acc;
        let (entity, before) = match target {
            Off::Vertex(v) => (
                Entity::Vertex(v),
                draft.vertex_mut(v).map(|rec| rec.accuracy.replace(after)),
            ),
            Off::Use(f, e, sense) => {
                // The face's accuracy is its uses' bounds: the raise is reported on it.
                let mut before = None;
                for u in draft
                    .face_mut(f)
                    .into_iter()
                    .flat_map(|rec| &mut rec.loops)
                    .flat_map(|l| &mut l.uses)
                    .filter(|u| u.edge == e && u.sense == sense)
                {
                    before = Some(u.bound.replace(Arc::clone(&after)));
                }
                (Entity::Face(f), before)
            }
        };
        let Some(before) = before else {
            return Err(cause);
        };
        if let Some(d) = again.and_then(|i| done.get_mut(i)) {
            // The first raise keeps its `before`.
            if let Some(r) = raised.get_mut(d.1) {
                r.after = acc;
            }
            d.2 = gap;
            d.3 = d.3.saturating_add(1);
        } else {
            done.push((target, raised.len(), gap, 1));
            raised.push(Raise {
                entity,
                before: before.map_or(Accuracy::ZERO, |r| r.acc),
                after: acc,
            });
        }
    }
}

/// `shell` turned the other way out: each face with it on a side has its two sides swapped,
/// so its normal points to what was its back. Exact (no geometry moves) and every id stays.
fn reverse(draft: &mut Draft, shell: ShellId) {
    let faces: Vec<FaceId> = draft
        .faces()
        .filter(|f| f.record().sides.contains(&shell))
        .map(scx_brep::Face::id)
        .collect();
    for f in faces {
        if let Some(rec) = draft.face_mut(f) {
            rec.sides.swap(0, 1);
        }
    }
}

/// What a gap cause leaves off and the gap that puts it within: a curve or use end off its
/// vertex raises the vertex (its reach alone then covers it), a pcurve off its edge raises
/// that use's bound.
fn off(cause: &FinishCause) -> Option<(Off, f64)> {
    match cause {
        FinishCause::Geometry(
            GeometryCause::EdgeEndOffVertex { vertex, gap, .. }
            | GeometryCause::UseEndOffVertex { vertex, gap, .. },
        ) => Some((Off::Vertex(*vertex), gap.mm())),
        FinishCause::Geometry(GeometryCause::PcurveOffEdge {
            face,
            edge,
            sense,
            gap,
            ..
        }) => Some((Off::Use(*face, *edge, *sense), gap.mm())),
        _ => None,
    }
}

/// The record entity a finish cause names first, where the record has it.
fn site(index: &Index, cause: &FinishCause) -> Option<Site> {
    let e = match cause {
        FinishCause::Geometry(g) => match *g {
            GeometryCause::EdgeEndOffVertex { edge, .. }
            | GeometryCause::EdgeTooShort { edge, .. } => Entity::Edge(edge),
            GeometryCause::OutsideDomain { face, .. }
            | GeometryCause::PcurveOffEdge { face, .. }
            | GeometryCause::UseEndOffVertex { face, .. } => Entity::Face(face),
            _ => return g.face().and_then(|f| index.site_of(Entity::Face(f))),
        },
        _ => return None,
    };
    index.site_of(e)
}

impl scx_brep::Located for OpenCause {
    fn loci(&self) -> Vec<scx_brep::Locus> {
        match self {
            Self::Build(c0) => c0.loci(),
            Self::Finish(c0) => c0.loci(),
            Self::Stitch(c0) => c0.loci(),
        }
    }
}

impl scx_brep::Located for OpenError {
    fn loci(&self) -> Vec<scx_brep::Locus> {
        self.cause.loci()
    }
}
