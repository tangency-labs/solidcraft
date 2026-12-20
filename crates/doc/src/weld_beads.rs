//! Weld beads in the Welds folder (#15131): each weld of the design is built where its picks'
//! names find its parts ([`crate::weld_follow::follow_weld`], through the one builder,
//! [`crate::weld_build::build_weld`]), on the model's final state after every feature.
//!
//! A bead is display only, for the Welds folder: it is not listed under Bodies and the model's
//! state does not hold it, so mass properties, assembly mass and exports leave it out.
//! Most of the time a weld needs no real body. Beads become bodies of the model only through
//! "Convert welds to bodies" (not built yet, #24180 W78), when the user asks for it.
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
//! - A bead that runs into a part its weld does not join gets a notice naming that part
//!   ([`WeldNotice::Clash`], #24180 W60): their boxes first, then the exact shared material,
//!   counted where it is thicker than the zone tolerance every way. Each bead and part pair is
//!   checked again only when one of them changes; a check the kernel could not finish (a
//!   refusal, a cancelled evaluation) is not kept. Only fillet, butt and edge welds are checked
//!   for now: their picks name every part they join, while a spot, seam or projection weld finds
//!   its lower sheets itself.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use solidcraft_geom::Aabb3;
use solidcraft_kernel::Body;

use crate::weld::WeldRecord;
use crate::weld_build::WeldNotice;
use crate::weld_follow::{WeldStatus, follow_weld};
use crate::{Document, ModelBody, ModelState};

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
    /// Each bead and third part checked for a clash, by their solid ids: the material they share.
    clashes: BTreeMap<(usize, usize), Option<Shared>>,
}

/// The material a bead shares with a part: its volume and its box.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shared {
    volume: f64,
    bounds: Aabb3,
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
    parts: Vec<Body>,
    beads: Arc<[Body]>,
    /// What the weld's builder said of it; none when it does not build.
    notices: Option<Arc<[WeldNotice]>>,
    /// The builder's notices and the clashes of its beads with the model's other parts.
    told: Option<Arc<[WeldNotice]>>,
    /// When it does not build: its beads as it last built, in [`BEAD_COLOR`], if it ever did.
    last_good: Option<Arc<[Body]>>,
}

impl Beads {
    /// The notices of weld `id` as last built, when its beads are built on `base` and it built.
    pub(crate) fn notices_on(&self, base: &Arc<ModelState>, id: u64) -> Option<&[WeldNotice]> {
        self.laid.as_ref().filter(|l| Arc::ptr_eq(&l.base, base))?;
        self.built.get(&id).and_then(|b| b.told.as_deref())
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
        let mut checked = BTreeMap::new();
        for record in &doc.welds {
            let read = parts_read(record, base);
            // a notice naming a part the weld found itself (a spot's upper sheet) is kept only
            // while that part keeps its name (CodeRabbit on #29090)
            let named = |b: &Built| {
                b.notices.iter().flat_map(|n| n.iter()).all(|n| match n {
                    WeldNotice::FitUp { part, .. } => base.bodies.iter().any(|x| &x.name == part),
                    _ => true,
                })
            };
            let before = self.built.remove(&record.id);
            let (beads, notices, last_good) = match before {
                Some(b) if b.settings == record.settings && same_parts(&b.parts, &read) && named(&b) => (b.beads, b.notices, b.last_good),
                before => {
                    let (beads, notices) = build(record, &parts);
                    // a weld that does not build keeps the beads it last built (W67)
                    let last_good = match before {
                        _ if !beads.is_empty() => None,
                        Some(b) if !b.beads.is_empty() => Some(b.beads),
                        Some(b) => b.last_good,
                        None => None,
                    };
                    (beads, notices, last_good)
                }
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
            let told = notices.as_ref().map(|n| {
                let mut all = n.to_vec();
                if CHECKED_TYPES.contains(&record.settings.weld_type.as_str()) {
                    all.extend(clashes(&beads, &read, base, &mut self.clashes, &mut checked));
                }
                Arc::from(all)
            });
            built.insert(record.id, Built { settings: record.settings.clone(), parts: read, beads, notices, told, last_good });
        }
        self.built = built;
        self.clashes = checked;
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

/// The weld `record` built on `parts`, its beads in [`BEAD_COLOR`] and its notices; no beads and
/// no notices when it does not build.
fn build(record: &WeldRecord, parts: &[&ModelBody]) -> (Arc<[Body]>, Option<Arc<[WeldNotice]>>) {
    let followed = follow_weld(&record.settings, parts);
    match (followed.status, followed.built) {
        (WeldStatus::Built, Some(built)) => (built.bodies.into_iter().map(|b| b.with_color(Some(BEAD_COLOR))).collect(), Some(built.notices.into())),
        _ => (Arc::from([]), None),
    }
}

/// The weld types whose beads are checked for clashes: their picks name every part they join.
const CHECKED_TYPES: [&str; 3] = ["fillet", "butt", "edge"];

/// The clashes of `beads` with the parts of `base` other than `own` (#24180 W60), one notice per
/// part, its shared material summed over the beads. Each pair is taken from `old` when checked
/// before, else checked now; every pair used goes into `checked`.
fn clashes(
    beads: &[Body],
    own: &[Body],
    base: &ModelState,
    old: &mut BTreeMap<(usize, usize), Option<Shared>>,
    checked: &mut BTreeMap<(usize, usize), Option<Shared>>,
) -> Vec<WeldNotice> {
    // a weld reading every part (a pick naming none) has no third part
    if beads.is_empty() || own.len() >= base.bodies.len() {
        return Vec::new();
    }
    let Ok(zone) = solidcraft_kernel::profiles::zone_tolerance() else {
        return Vec::new();
    };
    let mut notices = Vec::new();
    for part in &base.bodies {
        if own.iter().any(|o| o.solid_id() == part.body.solid_id()) {
            continue;
        }
        let mut sum: Option<Shared> = None;
        for bead in beads {
            let key = (bead.solid_id(), part.body.solid_id());
            let shared = match old.remove(&key).or_else(|| checked.get(&key).copied()) {
                Some(known) => Some(known),
                None => shared(bead, &part.body, zone),
            };
            // only a finished check is kept
            if let Some(known) = shared {
                checked.insert(key, known);
            }
            if let Some(Some(s)) = shared {
                sum = Some(match sum {
                    None => s,
                    Some(t) => Shared { volume: t.volume + s.volume, bounds: t.bounds.union(&s.bounds) },
                });
            }
        }
        if let Some(s) = sum {
            let (from, to, at) = (s.bounds.min.into(), s.bounds.max.into(), s.bounds.center().into());
            notices.push(WeldNotice::Clash { part: part.name.clone(), volume: s.volume, from, to, at });
        }
    }
    notices
}

/// The material `bead` shares with `part`: none where their boxes are apart or where they only
/// touch (thinner than `zone` some way). `None` where the kernel could not say (a mesh part, a
/// refusal, a cancelled evaluation): not a finished check.
fn shared(bead: &Body, part: &Body, zone: f64) -> Option<Option<Shared>> {
    // boxes shrunk by half the zone on every side: apart or thinner than it, they do not meet
    let (a, b) = (bead.exact_bounds().ok()?.inflated(-zone / 2.0), part.exact_bounds().ok()?.inflated(-zone / 2.0));
    if a.is_empty() || b.is_empty() || !a.meets(&b) {
        return Some(None);
    }
    let piece = match solidcraft_kernel::boolean(bead, part, solidcraft_kernel::BoolOp::Intersect) {
        Ok(Some(piece)) => piece,
        Ok(None) => return Some(None),
        Err(_) => return None,
    };
    let bounds = piece.exact_bounds().ok()?;
    if bounds.inflated(-zone / 2.0).is_empty() {
        return Some(None);
    }
    let volume = piece.volume_at(1e-9)?;
    Some((volume > 0.0).then_some(Shared { volume, bounds }))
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
