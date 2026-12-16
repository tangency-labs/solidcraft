//! Weld beads as bodies of the model (#15131): each weld of the design is built where its picks'
//! names find its parts ([`crate::weld_follow::follow_weld`], through the one builder,
//! [`crate::weld_build::build_weld`]) and its beads are added to the model's final state after
//! every feature, as a weldment's beads come after its members. So they are shown, measured,
//! exported and drawn as the design's other bodies are.
//!
//! - A bead is named after its weld: `W1 bead`, or the weld's label (`Rail weld bead`); a weld
//!   built as several bodies gives `W1 bead`, `W1 bead (2)`… A name a body of the design already
//!   has is never taken: the bead gets the next number.
//! - Its `feature` is the weld's id, which no feature has (welds and features draw their ids from
//!   the one counter).
//! - It is shown in [`BEAD_COLOR`] unless the design gives that body a look of its own.
//! - Only the final state has them: no feature is evaluated on a bead, and a weld that does not
//!   build (lost, failed, its part suppressed) adds nothing; `weld.status` says why.
//! - A built weld's notices are kept with its beads ([`Beads::notices`]), so the weld panel reads
//!   them without building the weld again (#24180 W19).
//! - A weld is built again only when its settings or one of the parts its picks name change; a
//!   weld with a pick that names no part (a fixed point) is built again when any part changes.
//!   Parts that only moved, all by one rigid motion (a weldment moved as one, #24180), carry its
//!   beads by that motion instead ([`carried_motion`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use solidcraft_kernel::Body;

use cad_values::Vec3;

use crate::weld::{WeldRecord, WeldSettings};
use crate::weld_build::{WeldNotice, same_float_path};
use crate::weld_follow::{WeldStatus, follow_floating, follow_weld};
use crate::{Document, Mat, ModelBody, ModelState};

/// The colour a weld bead is shown and exported in when the design gives it no look of its own
/// (sRGB, 0–1): a dark bronze, apart from the default grey of the parts.
pub const BEAD_COLOR: [f32; 3] = [0.70, 0.45, 0.22];

/// The beads laid on a model's final state, and each weld's beads as last built.
#[derive(Clone, Debug, Default)]
pub(crate) struct Beads {
    /// The final state they were laid on, the welds they were laid for, and that state with them.
    laid: Option<Laid>,
    /// Each weld's beads by its id, with what they were built from.
    built: BTreeMap<u64, Built>,
}

#[derive(Clone, Debug)]
struct Laid {
    base: Arc<ModelState>,
    welds: Vec<WeldRecord>,
    shown: Arc<ModelState>,
}

/// One weld's beads, none when it does not build, and the inputs they were built from: its
/// settings and the parts it reads. The parts are held, so their identities stay theirs.
#[derive(Clone, Debug)]
struct Built {
    settings: crate::weld::WeldSettings,
    /// The final state they were built on (or carried to).
    on: Arc<ModelState>,
    parts: Vec<Body>,
    beads: Arc<[Body]>,
    /// What the weld's builder said of it; none when it does not build.
    notices: Option<Arc<[WeldNotice]>>,
}

impl Beads {
    /// `base` with the beads of `doc`'s welds, when they are laid on it.
    /// The notices of weld `id` as last built, when its beads are laid on `base` and it built.
    pub(crate) fn notices_on(&self, base: &Arc<ModelState>, id: u64) -> Option<&[WeldNotice]> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base))?;
        self.built.get(&id).and_then(|b| b.notices.as_deref())
    }

    pub(crate) fn shown_on(&self, base: &Arc<ModelState>) -> Option<Arc<ModelState>> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base)).map(|l| l.shown.clone())
    }

    /// Lays the beads of `doc`'s welds on `base`, the model's final state. Nothing is built when
    /// the welds and the state are those of the last call; a weld whose settings and parts are
    /// unchanged keeps its beads.
    pub(crate) fn lay(&mut self, doc: &Document, base: &Arc<ModelState>) {
        if doc.welds.is_empty() {
            *self = Beads::default();
            return;
        }
        if self.laid.as_ref().is_some_and(|l| Arc::ptr_eq(&l.base, base) && l.welds == doc.welds) {
            return;
        }
        let _span = solidcraft_profile::span("doc", "weld beads");
        let parts: Vec<&ModelBody> = base.bodies.iter().collect();
        let mut taken: BTreeSet<String> = base.bodies.iter().map(|b| b.name.clone()).chain(base.reserved_body_names.iter().cloned()).collect();
        let mut bodies = base.bodies.clone();
        let mut built = BTreeMap::new();
        // a suppressed weld lays no bead (W87)
        for record in doc.welds.iter().filter(|w| !w.suppressed) {
            let read = parts_read(record, base);
            // a notice naming a part the weld found itself (a spot's upper sheet) is kept only
            // while that part keeps its name (CodeRabbit on #29090)
            let named = |b: &Built| {
                b.notices.iter().flat_map(|n| n.iter()).all(|n| match n {
                    WeldNotice::FitUp { part, .. } => base.bodies.iter().any(|x| &x.name == part),
                    _ => true,
                })
            };
            let kept =
                self.built.remove(&record.id).filter(|b| b.settings == record.settings && same_float_path(&record.settings, &b.on, base) && named(b));
            let (beads, notices) = match kept {
                Some(b) if same_parts(&b.parts, &read) => (b.beads, b.notices),
                Some(b) => match carried_motion(&record.settings, &b.on, base).and_then(|m| moved(&b.beads, &m)) {
                    Some(beads) => (beads, b.notices),
                    None => build(record, &parts, base),
                },
                None => build(record, &parts, base),
            };
            let stem = format!("{} bead", record.label.clone().unwrap_or_else(|| format!("W{}", record.number)));
            for bead in beads.iter() {
                let name = free_name(&stem, &taken);
                taken.insert(name.clone());
                bodies.push(ModelBody::new(name, bead.clone(), record.id));
            }
            built.insert(record.id, Built { settings: record.settings.clone(), on: base.clone(), parts: read, beads, notices });
        }
        let shown = Arc::new(base.with_bodies(bodies));
        self.built = built;
        self.laid = Some(Laid { base: base.clone(), welds: doc.welds.clone(), shown });
    }
}

/// The weld `record` built on `parts` (a floating weld along its sketch in `base`), its beads in
/// [`BEAD_COLOR`] and its notices; no beads and no notices when it does not build.
fn build(record: &WeldRecord, parts: &[&ModelBody], base: &ModelState) -> (Arc<[Body]>, Option<Arc<[WeldNotice]>>) {
    let followed = if record.settings.path.is_some() { follow_floating(&record.settings, base) } else { follow_weld(&record.settings, parts) };
    match (followed.status, followed.built) {
        (WeldStatus::Built, Some(built)) => (built.bodies.into_iter().map(|b| b.with_color(Some(BEAD_COLOR))).collect(), Some(built.notices.into())),
        _ => (Arc::from([]), None),
    }
}

/// The parts of `base` the weld `record` reads: those its picks name, or every part when a pick
/// names none (its sheets are found under a fixed point).
fn parts_read(record: &WeldRecord, base: &ModelState) -> Vec<Body> {
    let picks = || record.settings.picks.values().flatten();
    if picks().any(|p| p.body.is_none()) {
        return base.bodies.iter().map(|b| b.body.clone()).collect();
    }
    let names: BTreeSet<&str> = picks().filter_map(|p| p.body.as_deref()).collect();
    base.bodies.iter().filter(|b| names.contains(b.name.as_str())).map(|b| b.body.clone()).collect()
}

/// The one rigid motion that took every part weld `settings` names from `was` to `now`, each the
/// same part moved and its shape as it was: the weld's beads moved by it are its beads on `now`,
/// with no build (#24180: a weldment moved as one). `None` when a pick names no part, a part is
/// missing or changed, or the parts moved apart.
pub fn carried_motion(settings: &WeldSettings, was: &ModelState, now: &ModelState) -> Option<Mat> {
    let names: BTreeSet<&str> = settings.picks.values().flatten().map(|p| p.body.as_deref()).collect::<Option<_>>()?;
    let mut motion: Option<Mat> = None;
    for name in names {
        let m = moved_from(now.body(name)?, was.body(name)?)?;
        match &motion {
            None => motion = Some(m),
            Some(first) if same_motion(first, &m) => {}
            Some(_) => return None,
        }
    }
    motion
}

/// The rigid motion that takes part `was` to `now` when `now` is `was` moved and nothing else: a
/// placement of the same solid elsewhere ([`ModelBody::display_moved_from`]), or a body a Move
/// moved in place (the Move carries its support frame), every vertex checked to lie where the
/// motion takes `was`'s.
fn moved_from(now: &ModelBody, was: &ModelBody) -> Option<Mat> {
    if let Some(m) = now.display_moved_from(was) {
        return Some(m);
    }
    let m = crate::mat_mul(&now.support_frame(), &crate::mat_inverse(&was.support_frame())?);
    let (a, b) = (&was.body, &now.body);
    let n = a.vertex_count();
    if n == 0 || n != b.vertex_count() || a.face_count() != b.face_count() {
        return None;
    }
    let lies_at = |p: Vec3, q: Vec3| {
        let p = crate::apply_point(&m, p);
        [(p.x, q.x), (p.y, q.y), (p.z, q.z)].iter().all(|(u, v)| (u - v).abs() <= SAME * (1.0 + v.abs()))
    };
    (0..n).all(|i| a.vertex_point(i).zip(b.vertex_point(i)).is_some_and(|(p, q)| lies_at(p, q))).then_some(m)
}

/// How near two coordinates or matrix entries count as the same, relative to their size: rounding
/// of one rigid motion worked out two ways, far below any bead's accuracy.
const SAME: f64 = 1e-9;

fn same_motion(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= SAME * (1.0 + x.abs()))
}

/// `beads` moved by `m`, in [`BEAD_COLOR`]; `None` when one cannot be placed.
fn moved(beads: &[Body], m: &Mat) -> Option<Arc<[Body]>> {
    beads.iter().map(|b| crate::kernel::place_matrix(b, *m).ok().map(|b| b.with_color(Some(BEAD_COLOR)))).collect()
}

fn same_parts(a: &[Body], b: &[Body]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.solid_id() == b.solid_id())
}

/// `stem`, or `stem (2)`, `stem (3)`… : the first that no body has.
fn free_name(stem: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(stem) {
        return stem.to_owned();
    }
    (2..).map(|n| format!("{stem} ({n})")).find(|name| !taken.contains(name)).unwrap_or_else(|| stem.to_owned())
}
