//! Weld beads in the Welds folder (#15131): each weld of the design is built where its picks'
//! names find its parts ([`crate::weld_follow::follow_weld`], through the one builder,
//! [`crate::weld_build::build_weld`]), on the model's final state after every feature.
//!
//! A bead is display only, for the Welds folder: it is not listed under Bodies and the model's
//! state does not hold it, so mass properties, assembly mass and exports leave it out.
//! Most of the time a weld needs no real body. Beads become bodies of the model only through
//! "Convert to Bodies" (`weld.to_bodies`, #24180 W78), when the user asks for it.
//!
//! - A bead is named after its weld: `W1 bead`, or the weld's label (`Rail weld bead`); a weld
//!   built as several bodies gives `W1 bead`, `W1 bead (2)`… A name a body of the design already
//!   has is never taken: the bead gets the next number, so a bead can keep its name as a body.
//! - Its `feature` is the weld's id, which no feature has (welds and features draw their ids from
//!   the one counter).
//! - It is shown in [`BEAD_COLOR`].
//! - A weld that built and then does not (refused, lost, ambiguous, its part suppressed) keeps its
//!   last good shape until it builds again (#24180 W67). The bead is the one it last built; what
//!   draws the Welds folder shows it in the theme's error colour, asking
//!   [`crate::Model::weld_shows_last_good`] with the bead's `feature` (the weld's id). `weld.status`
//!   says why, and that its bead is that last good shape. Only for the session: a weld that does
//!   not build when the design is opened has no bead.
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
use crate::weld_build::WeldNotice;
use crate::weld_follow::{WeldStatus, follow_floating, follow_weld};
use crate::weld_path::same_float_path;
use crate::{Document, Mat, ModelBody, ModelState};

/// The colour a weld bead is shown in (sRGB, 0–1): a dark bronze, apart from the default grey of
/// the parts.
pub const BEAD_COLOR: [f32; 3] = [0.70, 0.45, 0.22];

/// The beads built on a model's final state, and each weld's beads as last built.
#[derive(Clone, Debug, Default)]
pub(crate) struct Beads {
    /// The final state they were built on, the welds they were built for, and the beads.
    laid: Option<Laid>,
    /// Each weld's beads by its id, with what they were built from.
    built: BTreeMap<u64, Built>,
}

#[derive(Clone, Debug)]
struct Laid {
    base: Arc<ModelState>,
    welds: Vec<WeldRecord>,
    beads: Arc<[ModelBody]>,
    /// `base` with the beads after its bodies, for drawing only; `base` itself when there are none.
    drawn: Arc<ModelState>,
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
    /// When it does not build: its beads as it last built, in [`BEAD_COLOR`], if it ever did.
    last_good: Option<Arc<[Body]>>,
}

impl Beads {
    /// The notices of weld `id` as last built, when its beads are built on `base` and it built.
    pub(crate) fn notices_on(&self, base: &Arc<ModelState>, id: u64) -> Option<&[WeldNotice]> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base))?;
        self.built.get(&id).and_then(|b| b.notices.as_deref())
    }

    /// `base` with the beads of its welds after its bodies, to draw them; `None` when they were
    /// not built on it.
    pub(crate) fn drawn_on(&self, base: &Arc<ModelState>) -> Option<Arc<ModelState>> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base)).map(|l| l.drawn.clone())
    }

    /// Takes the kernel forms of the beads and of the parts each weld was built from, for a
    /// design in a background tab ([`crate::Model::release_background_forms`]): the beads are not
    /// in the model's state, so its release does not reach them. They are built again when used.
    pub(crate) fn take_kernel_forms(&self, out: &mut Vec<solidcraft_kernel::LetGoForm>) {
        for built in self.built.values() {
            for body in built.beads.iter().chain(&built.parts) {
                body.take_kernel_form(out);
            }
        }
        if let Some(laid) = &self.laid {
            for bead in laid.beads.iter() {
                bead.body.take_kernel_form(out);
            }
        }
    }

    /// The beads of the welds on `base`, when they were built on it.
    pub(crate) fn on(&self, base: &Arc<ModelState>) -> Option<Arc<[ModelBody]>> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base)).map(|l| l.beads.clone())
    }

    /// Whether the weld `id` does not build and shows its last good shape instead (W67).
    pub(crate) fn shows_last_good(&self, id: u64) -> bool {
        self.built.get(&id).is_some_and(|b| b.beads.is_empty() && b.last_good.is_some())
    }

    /// Builds the beads of `doc`'s welds on `base`, the model's final state. Nothing is built when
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
        let mut shown = Vec::new();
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
            // built again: a weld that does not build keeps the beads it last built (W67)
            let fresh = |before: Option<Built>| {
                let (beads, notices) = build(record, &parts, base);
                let last_good = match before {
                    _ if !beads.is_empty() => None,
                    Some(b) if !b.beads.is_empty() => Some(b.beads),
                    Some(b) => b.last_good,
                    None => None,
                };
                (beads, notices, last_good)
            };
            let before = self.built.remove(&record.id);
            let (beads, notices, last_good) = match before {
                Some(b) if b.settings == record.settings && same_float_path(&record.settings, &b.on, base) && named(&b) => {
                    if same_parts(&b.parts, &read) {
                        (b.beads, b.notices, b.last_good)
                    } else if let Some(beads) = carried_motion(&record.settings, &b.on, base).and_then(|m| moved(&b.beads, &m)) {
                        (beads, b.notices, b.last_good)
                    } else {
                        fresh(Some(b))
                    }
                }
                before => fresh(before),
            };
            let stem = format!("{} bead", record.label.clone().unwrap_or_else(|| format!("W{}", record.number)));
            let on_show: &[Body] = match &last_good {
                Some(good) if beads.is_empty() => good,
                _ => &beads,
            };
            for bead in on_show {
                let name = free_name(&stem, &taken);
                taken.insert(name.clone());
                shown.push(ModelBody::new(name, bead.clone(), record.id));
            }
            built.insert(record.id, Built { settings: record.settings.clone(), on: base.clone(), parts: read, beads, notices, last_good });
        }
        self.built = built;
        // Made once per lay, so a viewport that keys its meshes on the state's identity meshes
        // the beads once, not at every frame.
        let drawn = if shown.is_empty() {
            base.clone()
        } else {
            Arc::new(base.with_bodies(base.bodies.iter().cloned().chain(shown.iter().cloned()).collect()))
        };
        self.laid = Some(Laid { base: base.clone(), welds: doc.welds.clone(), beads: shown.into(), drawn });
    }
}

/// The weld `record` built on `parts` (a floating weld along its sketch in `base`), its beads in
/// [`BEAD_COLOR`] and its notices; no beads and no notices when it does not build.
fn build(record: &WeldRecord, parts: &[&ModelBody], base: &ModelState) -> (Arc<[Body]>, Option<Arc<[WeldNotice]>>) {
    let followed = if record.settings.path.is_some() { follow_floating(&record.settings, base) } else { follow_weld(&record.settings, parts) };
    match (followed.status, followed.built) {
        (WeldStatus::Built, Some(built)) => {
            // the weld's own colour (W68), else the beads'
            let colour = record.settings.bead_colour.map_or(BEAD_COLOR, |c| c.map(|v| f32::from(v) / 255.0));
            (built.bodies.into_iter().map(|b| b.with_color(Some(colour))).collect(), Some(built.notices.into()))
        }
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

/// `beads` moved by `m`, each in its colour; `None` when one cannot be placed.
fn moved(beads: &[Body], m: &Mat) -> Option<Arc<[Body]>> {
    beads.iter().map(|b| crate::kernel::place_matrix(b, *m).ok().map(|placed| placed.with_color(b.color().or(Some(BEAD_COLOR))))).collect()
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
