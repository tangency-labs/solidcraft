//! Every weld type built from its saved settings (T293, #15130): one entry point, [`build_weld`],
//! reads a weld's settings (its type, picks and sizes, [`WeldSettings`]) and the parts its picks
//! name, hands them to that type's builder and gives back the weld's bodies and what the user is
//! told, or the builder's refusal (which names the size that fits where the builder finds one).
//! Nothing else dispatches on the weld type: the app's `weld.create` and a weld rebuilt after its
//! parts changed both come here.
//!
//! The record's types are fillet, butt, edge, plug, spot, seam, stud, surfacing and tack. The ISO
//! 4063 process picks among the welds a spot or a seam can be: none or 2x a resistance weld, 23 a
//! projection weld, 1x (arc), 51 (electron beam) and 52 (laser) a fusion weld, tapered for the
//! beams and straight for arc (Q132–Q134); a fusion seam on a skin over a web is a stake weld.
//! Passes are shown on straight grooves; on other welds the weld builds with
//! [`WeldNotice::PassesNotShown`].
//!
//! How each type reads its picks (an edge or face pick names its part, the part's record index
//! and the point picked; a fixed point names none):
//!
//! | Type      | Picks                                                                                    |
//! |-----------|------------------------------------------------------------------------------------------|
//! | fillet    | `line`: edge picks, or face picks in pairs (the first leg's face first); the parts named   |
//! | butt      | `groove`: faces or edges of the two plates, any order (a plate's top face alone: its groove face is found); `area`: a plate's arrow-side faces where they are not found (several on a bent part); `backing`: the strip's face |
//! | spot      | `point`: a face pick per spot on the top sheet, or fixed points on it; `area`: the other sheets, else they are found under the place |
//! | seam      | `line`: face picks on the picked sheet, the path's corners in order; `area`: the other sheets |
//! | plug      | `hole`: the hole's wall or rim, or the plate's face round it (of several holes the one nearest the click); `area` or `hole`: a face of the part below, else it is found under the hole |
//! | tack      | `line` / `area`: faces of the two parts (the joint is found between them); `point`: fixed points (points mode) |
//! | edge      | `area` / `line`: faces or edges of the two plates (each pick's flush joint is found between them; runs that meet end to end are one weld round the plates' corner) |
//! | surfacing | `area`: face picks on the one part surfaced                                              |
//! | stud      | `ring`: the stud's foot edge or side face (none: a stud of size `d` at the point); `point` / `area`: the face it stands on |

use std::collections::BTreeMap;

use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, Contour, EdgeCurveKind, FaceSurface, FillOptions, KernelError, extrude_planar_regions, face_surface, fill_channel, revolve};

use crate::weld::WeldSettings;
use crate::weld_edge::{EdgeFace, EdgeNotice, EdgeRefusal, edge_weld_found};
use crate::weld_contact::{ContactEdge, contact_roots, display_fillets};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize, FilletWeld, fillet_weld};
use crate::weld_fillet_apart::fillet_weld_between;
use crate::weld_fusion::{FusionRefusal, FusionShape, FusionWeld, fusion_seam_site, fusion_weld};
use crate::weld_groove::{Backing, GroovePick, GrooveRefusal, MARK_HEIGHT, NoGroove, WeldNote, groove_weld, groove_weld_on_backing};
use crate::weld_groove_bent::{BentPick, BentRefusal, bent_groove_weld};
use crate::weld_groove_revolved::{RevolvedRefusal, revolved_groove_weld};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};
use crate::weld_passes::{PassRefusal, weld_passes};
use crate::weld_plug::{PROPOSED_CROWN, PlugFace, PlugFill, PlugRefusal, PlugStyle, plug_weld};
use crate::weld_projection::{Projection, ProjectionRefusal, ProjectionShape, ProjectionWeld, projection_site, projection_weld};
use crate::weld_seam::{SeamLook, SeamNotice, SeamPiece, SeamRefusal, SeamWeld, seam_site, seam_weld};
use crate::weld_spot::{SpotLook, SpotRefusal, SpotSide, spot_site, spot_site_curved, spot_weld_on};
use crate::weld_stake::{StakeNotice, StakeRefusal, StakeTolerances, StakeWeld, stake_site, stake_weld};
use crate::weld_stud::{StudNotice, StudProcess, StudRefusal, stud_site_at_point, stud_site_from_edge, stud_site_from_side};
use crate::weld_surfacing::{LayerEdges, Rows, SurfacingNotice, SurfacingRefusal, SurfacingStyle, surfacing};
use crate::weld_tack::{TackJoint, TackNotice, TackPlacement, TackRefusal, tack_weld};
use crate::weld_tolerance::{Family, Level};

pub mod curved;

/// A fusion weld's depth into the lower sheet when nothing else is given: half of it (Q134).
const FUSION_DEPTH: f64 = 0.5;
/// A convex or concave face's height when the weld gives no `h`: 1 mm (decided for fillet and
/// plug welds).
const FACE_HEIGHT: f64 = 1.0;
/// A surfacing row's overlap when the weld gives none: half a bead (Q197).
const ROW_OVERLAP: f64 = 0.5;
/// A point this near a part lies on it (mm).
const TOUCH: f64 = 0.05;
/// How far along a spot's line into the stack its sheets are looked for when none is picked (mm).
const STACK_REACH: f64 = 10.0;
/// How far from a plug's hole the part below may be when it is not picked (mm).
const BELOW_REACH: f64 = 2.0;

/// A weld built: its bodies, for display, and what the user is told.
#[derive(Clone)]
pub struct BuiltWeld {
    pub bodies: Vec<Body>,
    pub notices: Vec<WeldNotice>,
}

/// Something about a weld that builds the user should know, in its builder's words.
#[derive(Debug, Clone, PartialEq)]
pub enum WeldNotice {
    Fillet(crate::weld_fillet::FilletNotice),
    /// A fillet across a gap between two parts.
    FilletApart(crate::weld_fillet_apart::FilletNotice),
    Groove(WeldNote),
    /// A resistance seam's, a fusion weld's or a stake weld's path.
    Seam(SeamNotice),
    Stake(StakeNotice),
    Edge(EdgeNotice),
    Stud(StudNotice),
    Surfacing(SurfacingNotice),
    Tack(TackNotice),
    /// The part below a plug weld lies `gap` under the hole: the gap is not filled.
    PlugGap {
        gap: f64,
    },
    /// An edge weld's runs close a loop round the plates: it runs all around and has no ends.
    AllAround,
    /// An All around continuation needs a separate joint classification.
    WideContact { peak_deg: f64 },
    ContactLegLimited { share: f64 },
    PostProfileLimited,
    /// What the curved bead builder left out or could not do ([`curved`]), in words.
    Curved(String),
    /// The weld asks for its passes, which are shown on straight grooves only for now.
    PassesNotShown,
    /// The size asked for does not fit the joint: the weld is built at `share` of it (0 to 1).
    SizeReduced {
        share: f64,
    },
    /// The root bead asked for is too high for the root opening: it is drawn `height` high, or
    /// not at all (the joint is closed at the root).
    RootBead {
        height: Option<f64>,
    },
    /// A fillet's penetration is kept with the weld but not drawn: the joint is not one of two
    /// flat faces, or it is the kernel's own other side.
    PenetrationNotDrawn,
    /// A fillet's throat with penetration (s) is not larger than its throat `throat`: there is
    /// no penetration to draw.
    PenetrationTooSmall {
        throat: f64,
    },
    /// `count` of a fillet's picks name no inside corner: left out, the rest built.
    PicksSkipped {
        count: usize,
    },
    /// A fillet's convex face asked `asked` high is too high for its narrow face (a sharp corner):
    /// drawn `height` high, the most that fits (Q135).
    FaceHeightReduced {
        asked: f64,
        height: f64,
    },
}

impl WeldNotice {
    /// The notice in words, for the ones the weld tool shows next to its preview; `None` for the
    /// rest (they have no text yet).
    pub fn text(&self) -> Option<String> {
        match self {
            Self::SizeReduced { share } => {
                Some(format!("The size is too large for this joint: the weld is drawn at {:.0} % of it, the largest that fits.", share * 100.0))
            }
            Self::RootBead { height: Some(height) } => {
                Some(format!("The root opening is too narrow for the root bead asked for: it is drawn {height:.1} mm high."))
            }
            Self::RootBead { height: None } => {
                Some("No root bead is drawn: the joint is closed at the root, or too narrow there for one. Open the gap between the plates.".to_owned())
            }
            Self::PenetrationNotDrawn => {
                Some("The penetration is kept with the weld, but drawn only where two flat faces meet in a straight corner.".to_owned())
            }
            Self::PenetrationTooSmall { throat } => Some(format!(
                "No penetration is drawn: the throat with penetration (s) has to be larger than the weld's throat ({throat:.1} mm). It is the throat plus the depth fused past the corner."
            )),
            Self::PicksSkipped { count } => Some(format!("{count} of the picks name no inside corner and were left out.")),
            Self::FaceHeightReduced { asked, height } => Some(format!(
                "A convex face {asked:.2} mm high does not fit on this narrow fillet: it is drawn {height:.2} mm high, the most that fits."
            )),
            Self::PassesNotShown => Some("Passes are shown on straight grooves only for now.".to_owned()),
            Self::PlugGap { gap } => Some(format!("The part below lies {gap:.2} mm under the hole: the gap is not filled.")),
            Self::PostProfileLimited => Some("The weld contour was reduced locally to keep it between the supported toes. Check the local throat.".into()),
            Self::ContactLegLimited { share } => Some(format!(
                "The shortest supported leg is {:.1}% of its requested length. Check the local throat where the part ends.", share * 100.0
            )),
            Self::WideContact { peak_deg } => Some(format!(
                "All around continues past 135° (largest sampled opening {peak_deg:.2}°). Review the joint classification on that stretch."
            )),
            Self::Curved(what) => Some(what.clone()),
            Self::AllAround => Some("The picked edges close a loop: the weld runs all around and has no ends.".to_owned()),
            _ => None,
        }
    }
}

/// Why a weld does not build: its picks, or its builder's refusal.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WeldBuildRefusal {
    #[error("the weld's picks do not say where it goes: {0}")]
    Picks(&'static str),
    #[error("the weld names a part that is not there: {0}")]
    PartMissing(String),
    #[error("the weld has no size {0}")]
    NoSize(&'static str),
    #[error("not built yet: {0}")]
    NotBuiltYet(&'static str),
    #[error(transparent)]
    Fillet(#[from] crate::weld_fillet::FilletRefusal),
    #[error(transparent)]
    FilletApart(#[from] crate::weld_fillet_apart::FilletRefusal),
    #[error(transparent)]
    Groove(#[from] GrooveRefusal),
    #[error(transparent)]
    Revolved(#[from] RevolvedRefusal),
    #[error(transparent)]
    Bent(#[from] BentRefusal),
    #[error(transparent)]
    Passes(#[from] PassRefusal),
    #[error(transparent)]
    Spot(#[from] SpotRefusal),
    #[error(transparent)]
    Seam(#[from] SeamRefusal),
    #[error(transparent)]
    Projection(#[from] ProjectionRefusal),
    #[error(transparent)]
    Fusion(#[from] FusionRefusal),
    #[error(transparent)]
    Stake(#[from] StakeRefusal),
    #[error(transparent)]
    Plug(#[from] PlugRefusal),
    #[error(transparent)]
    Tack(#[from] TackRefusal),
    #[error(transparent)]
    Edge(#[from] EdgeRefusal),
    #[error(transparent)]
    Surfacing(#[from] SurfacingRefusal),
    #[error(transparent)]
    Stud(#[from] StudRefusal),
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, WeldBuildRefusal>;

// The editor owns the cache. Nothing here outlives the dialog, enters
// a weld record, or supplies an approximate body to the exact builder.
#[derive(Clone)]
pub struct WeldEdit {
    /// Joints of several parts are built with curved beads ([`curved`]).
    curved: bool,
    /// The last joint read for curved beads.
    joint: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<curved::JointRead>>>>,
    /// The last joint's curved beads before their cuts.
    sewn: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<curved::SewnJoint>>>>,
    revision: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    path: std::sync::Arc<std::sync::Mutex<Option<DraftEntry>>>,
    branches: std::sync::Arc<std::sync::Mutex<Vec<CachedBranch>>>,
}

impl Default for WeldEdit {
    fn default() -> Self {
        Self::with_curved(curved::on())
    }
}

type ModelSnapshot = std::sync::Arc<Vec<(String,Body)>>;

fn snapshot(parts: &[(&str,&Body)]) -> ModelSnapshot {
    std::sync::Arc::new(parts.iter().map(|&(name,body)| (name.to_owned(),body.clone())).collect())
}

struct DraftEntry {
    model: ModelSnapshot,
    picks: Vec<crate::weld::WeldPick>,
    around: bool,
    path: std::sync::Arc<crate::weld_contact::DraftPath>,
}

type Tube = (usize, Vec<usize>, crate::weld_contact::CrossingTube);

// Keep non-tube slots fixed. Among crossing tubes trim the supporting
// tube before one coped onto it, independent of the body list order.
fn stock_order(count:usize, cutters:&[Tube]) -> Vec<usize> {
    let mut order: Vec<_> = (0..count).collect();
    let mut pending: Vec<_> = (0..count).filter(|id| cutters.iter().any(|c| c.0==*id)).collect();
    for slot in pending.clone() {
        let next = pending.iter().position(|id| {
            !cutters.iter().any(|(part,on,_)| part==id && on.iter().any(|p| pending.contains(p)))
        }).unwrap_or(0);
        order[slot] = pending.remove(next);
    }
    order
}

struct CachedBranch {
    model: ModelSnapshot,
    settings: WeldSettings,
    selected: Vec<ContactEdge>,
    tubes: Vec<Tube>,
    // Include the uncut envelope. An edit that moves an obstruction
    // out of the way must restore material removed by the old cut.
    envelope: Vec<(Vec3,Vec3)>,
    built: BuiltWeld,
}

impl CachedBranch {
    fn touches(&self, id:usize, body:&Body) -> bool {
        if self.selected.iter().any(|e| e.part==id || e.on==id) { return true; }
        let Ok(b) = body.exact_bounds() else { return true };
        self.envelope.iter().any(|&(lo,hi)| {
            let d = hi.min(b.max)-lo.max(b.min);
            d.x>=-TOUCH && d.y>=-TOUCH && d.z>=-TOUCH
        })
    }

    fn matches(&self, parts:&[(&str,&Body)], selected:&[ContactEdge], settings:&WeldSettings, tubes:&[Tube]) -> bool {
        self.selected==selected && self.settings==*settings && self.tubes==tubes
            && self.model.len()==parts.len()
            && self.model.iter().zip(parts).enumerate().all(|(id,((old_name,old),&(name,new)))| {
                old_name==name && (old.same_shape(new) || (!self.touches(id,old) && !self.touches(id,new)))
            })
    }
}

/// One revision of an open weld editor. New requests supersede old ones.
#[derive(Clone)]
pub struct WeldTask {
    edit: WeldEdit,
    revision: usize,
}

impl WeldEdit {
    /// An editor that builds joints of several parts with curved beads, or in triangles.
    pub fn with_curved(curved: bool) -> Self {
        Self { curved, joint: Default::default(), sewn: Default::default(), revision: Default::default(), path: Default::default(), branches: Default::default() }
    }

    pub fn next_task(&self) -> WeldTask {
        let revision = self.revision.fetch_add(1,std::sync::atomic::Ordering::Relaxed).wrapping_add(1);
        WeldTask { edit:self.clone(),revision }
    }
}

impl WeldTask {
    pub fn current(&self) -> bool {
        self.revision==self.edit.revision.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What can be shown before the weld is built, and what to say about it: a joint's curved
    /// beads before their cuts (kept, so that [`WeldTask::build`] cuts these), else the mesh of
    /// [`WeldTask::draft`].
    pub fn draft_beads(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<Body>, Vec<String>)> {
        if !self.current() {
            return None;
        }
        if self.edit.curved && let Some(joint) = curved::joint(s, parts, Some(self)) {
            let beads = curved::sewn(s, parts, &joint, Some(self)).ok()?.bodies();
            return (!beads.is_empty()).then(|| (beads, vec!["Curved beads, not cut yet. Cutting them off at the other parts…".into()]));
        }
        Some((vec![self.draft(s, parts)?], vec!["Approximate fillet. Checking the exact weld…".into()]))
    }

    /// A transient display mesh only. The final weld always uses build().
    pub fn draft(&self,s:&WeldSettings,parts:&[(&str,&Body)]) -> Option<Body> {
        if !self.current() || s.weld_type!="fillet" || s.spans.is_some() || s.stretch.is_some()
            || s.both_sides || s.side=="other" { return None; }
        let picks = s.picks.get("line")?;
        let (size,face,_) = fillet_profile(s).ok()?;
        let cached = self.edit.path.lock().ok()?.as_ref().filter(|entry| {
            entry.picks==*picks && entry.around==s.all_around && entry.model.len()==parts.len()
                && entry.model.iter().zip(parts).all(|((n,b),&(name,body))| n==name && b.same_shape(body))
        }).map(|entry| entry.path.clone());
        let path = if let Some(path)=cached { path } else {
            let line = picked(s,"line",parts).ok()?;
            let edges = contact_edges(&line,parts,s.all_around,true)?;
            let parents: Vec<_> = parts.iter().map(|p| p.1).collect();
            let path = std::sync::Arc::new(crate::weld_contact::DraftPath::read(&parents,&edges,s.all_around));
            let mut slot = self.edit.path.lock().ok()?;
            if !self.current() { return None; }
            *slot = Some(DraftEntry { model:snapshot(parts), picks:picks.clone(), around:s.all_around, path:path.clone() });
            path
        };
        path.mesh(size,face)
    }

    pub fn build(&self,s:&WeldSettings,parts:&[(&str,&Body)]) -> Result<BuiltWeld> {
        build_request(s,parts,Some(self),self.edit.curved)
    }
}

/// Builds the weld `settings` describe (a [`crate::weld::WeldRecord`]'s settings) among `parts`,
/// each with the name its picks give it. The parts are only read.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for picks that do not say where the weld goes,
/// [`WeldBuildRefusal::PartMissing`] for a pick naming a part not among `parts`,
/// [`WeldBuildRefusal::NoSize`] for a size the type needs, [`WeldBuildRefusal::NotBuiltYet`] for
/// what no builder takes yet; the builder's refusal otherwise.
pub fn build_weld(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    build_weld_with(settings, parts, curved::on())
}

/// [`build_weld`] with the curved bead builder on or off, whatever the environment says.
#[doc(hidden)]
pub fn build_weld_with(settings: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Result<BuiltWeld> {
    build_request(settings, parts, None, curved)
}

/// The roots the curved builder lays the beads of `settings` along; `None` for a weld it is not for.
#[doc(hidden)]
pub fn curved_joint_roots(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<crate::weld_contact::Root>> {
    Some(curved::joint(settings, parts, None)?.roots.clone())
}

/// How the curved builder ends the bead along each of those `roots`.
#[doc(hidden)]
pub fn curved_joint_ends(settings: &WeldSettings, parts: &[(&str, &Body)], roots: &[crate::weld_contact::Root]) -> Vec<solidcraft_weld_curved::Ends> {
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    curved::ends_of(&parents, roots, curved::end_of(settings))
}

fn build_request(settings:&WeldSettings,parts:&[(&str,&Body)],task:Option<&WeldTask>,curved:bool) -> Result<BuiltWeld> {
    if task.is_some_and(|t| !t.current()) {
        return Err(KernelError::Failed("superseded weld preview".into()).into());
    }
    let _span = solidcraft_profile::span("weld", "build_weld");
    let s = settings;
    let level = level(s);
    let mut built = match s.weld_type.as_str() {
        "fillet" => fillet(s, parts, level, task, curved)?,
        "butt" => return butt(s, parts).and_then(|built| butt_to_stretch(s, parts, built)),
        "spot" => spot(s, parts)?,
        "seam" => seam(s, parts)?,
        "plug" => plug(s, parts)?,
        "tack" => tack(s, parts)?,
        "edge" => edge(s, parts, level)?,
        "surfacing" => surfaced(s, parts, level)?,
        "stud" => stud(s, parts, level)?,
        _ => return Err(WeldBuildRefusal::NotBuiltYet("a weld of an unknown type")),
    };
    if wants_passes(s) {
        built.notices.push(WeldNotice::PassesNotShown);
    }
    Ok(built)
}

/// One edge or face pick, read: the part (its place in `parts`), its record index, the point
/// picked on it and whether it is an edge.
#[derive(Clone, Copy)]
struct Picked {
    part: usize,
    index: usize,
    at: Option<[f64; 3]>,
    edge: bool,
}

/// The edge and face picks of group `kind`.
fn picked(s: &WeldSettings, kind: &str, parts: &[(&str, &Body)]) -> Result<Vec<Picked>> {
    let group = s.picks.get(kind).map_or(&[][..], Vec::as_slice);
    group
        .iter()
        .filter(|p| p.point.is_none())
        .map(|p| {
            let name = p.body.as_deref().ok_or(WeldBuildRefusal::Picks("an edge or face pick names no part"))?;
            let part = parts.iter().position(|(n, _)| *n == name).ok_or_else(|| WeldBuildRefusal::PartMissing(name.to_owned()))?;
            let index = p.index.ok_or(WeldBuildRefusal::Picks("an edge or face pick has no index"))?;
            // a face's point snapped onto the face: a click a hair off it (a part moved, a file
            // read back) is on it within the weld tolerance (Q135)
            // (the face is the one clicked, whatever the point: a click read off the display's
            // facets of a curved face lies a little off the face itself)
            let on_face = |q: [f64; 3]| parts[part].1.point_lies_on_face(index, q.into(), PICK_SNAP).ok().flatten().map(|v| [v.x, v.y, v.z]);
            let at = match (p.edge, p.face) {
                (Some(q), _) => Some(q),
                (None, Some(q)) => Some(on_face(q).unwrap_or(q)),
                (None, None) => None,
            };
            Ok(Picked { part, index, at, edge: p.edge.is_some() })
        })
        .collect()
}

/// The fixed points of group `kind`.
fn fixed(s: &WeldSettings, kind: &str) -> Vec<[f64; 3]> {
    s.picks.get(kind).map_or(&[][..], Vec::as_slice).iter().filter_map(|p| p.point).collect()
}

/// The parts the picks name, each once, in the order first named.
fn named(picks: &[&[Picked]]) -> Vec<usize> {
    let mut out = Vec::new();
    for p in picks.iter().copied().flatten() {
        if !out.contains(&p.part) {
            out.push(p.part);
        }
    }
    out
}

fn at(p: &Picked) -> Result<[f64; 3]> {
    p.at.ok_or(WeldBuildRefusal::Picks("a pick needs the point picked on it"))
}

fn size(s: &WeldSettings, key: &'static str) -> Result<f64> {
    s.size.get(key).copied().ok_or(WeldBuildRefusal::NoSize(key))
}

/// The weld's quality level (`ISO 5817-B`), C when it names none.
fn level(s: &WeldSettings) -> Level {
    match s.quality.as_deref().and_then(|q| q.rsplit_once('-')).map(|(_, l)| l) {
        Some("B") => Level::B,
        Some("D") => Level::D,
        _ => Level::C,
    }
}

/// "Passes shown" is on; a weld with no layout saved shows one pass.
fn wants_passes(s: &WeldSettings) -> bool {
    s.passes_shown
}

/// The groove fill's face: the weld's face, its height `h` (else [`FACE_HEIGHT`]).
fn contour(s: &WeldSettings) -> Contour {
    let h = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    match s.face.as_str() {
        "convex" => Contour::Convex { height: h },
        "concave" => Contour::Concave { depth: h },
        _ => Contour::Flat,
    }
}

/// A fillet on the side asked for: the arrow side (the joint picked), the other side (the corner
/// on the far side of the standing part), or one bead on each.
fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, task:Option<&WeldTask>, curved: bool) -> Result<BuiltWeld> {
    if curved && let Some(joint) = curved::joint(s, parts, task) {
        return curved::build(s, parts, &joint, task);
    }
    // a run closed round its joint (a ring round a stud, a rod or a tube) has one side only
    let closed = fillet_runs_closed(s, parts);
    let other = s.side == "other" && !closed;
    let contact = if !closed && (s.both_sides || !other) && s.stretch.is_none() {
        contact_edges(&picked(s, "line", parts)?, parts, s.all_around,false)
    } else {
        None
    };
    if s.all_around && !s.both_sides && s.spans.is_none()
        && let Some(edges) = contact.as_deref()
        && edges.iter().any(|e| e.part != edges[0].part)
    {
        return joined_contacts(s, parts, level, edges, task, None);
    }
    if s.both_sides && !closed {
        let mut built = fillet_side(s, parts, level, false, contact.as_deref(), false)?;
        let far = fillet_side(s, parts, level, true, None, false)?;
        built.bodies.extend(far.bodies);
        built.notices.extend(far.notices);
        return Ok(built);
    }
    let mut built = fillet_side(s, parts, level, other, contact.as_deref(), false)?;
    // all around a joint that is not closed: the bead on the standing part's other side as
    // well, where it has one to take (its ends are not welded round yet)
    // (a fillet laid along a contact line all around is the whole loop already)
    if s.all_around
        && !closed
        && contact.is_none()
        && far_side_is_free(s, parts)
        && let Ok(far) = fillet_side(s, parts, level, !other, None, false)
    {
        built.bodies.extend(far.bodies);
        built.notices.extend(far.notices);
    }
    Ok(built)
}

/// Whether a fillet all around its joints takes the corner behind the standing part as well:
/// every joint picked has one ([`far_pick`]), none of them is picked already (a web picked on
/// both sides, a block picked all the way round), and none lies inside a part (behind a tube's
/// wall, where a weld round the outside does not go).
fn far_side_is_free(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(line) = picked(s, "line", parts) else { return false };
    let (picks, _) = fillet_joints(&line, parts);
    // a joint by the two faces it lies between
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            key
        })
    };
    let named: Vec<[(usize, usize); 2]> = picks.iter().filter_map(&key).collect();
    !picks.is_empty()
        && picks.iter().all(|pick| {
            let Some(far) = far_pick(pick, parts) else { return false };
            let Some((pair, on)) = joint_faces(&far, parts) else { return false };
            // in the open: neither of its faces looks at its own part again
            let open = (0..2).all(|i| {
                let (part, _, n) = on[i];
                let seen = parts[part].1.face_hits_by_ray(vadd(pair[i], vscale(n, 0.01)), n);
                seen.is_ok_and(|hits| !hits.iter().any(|hit| hit.distance > 0.01))
            });
            // (behind a round bar lying on a plate the joint is between the same two faces)
            let picked_already = key(&far).is_none_or(|far| key(pick) != Some(far) && named.contains(&far));
            open && !picked_already
        })
}

/// Whether a fillet's run is closed: every joint its picks name is a ring ([`ring_joint`]: round
/// a stud, a rod or a tube standing on a flat face, a pin in a hole's mouth). Such a weld is all
/// around by itself, with no ends to shape and no other side. False for any other weld.
pub fn fillet_runs_closed(settings: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if settings.weld_type != "fillet" {
        return false;
    }
    let Ok(line) = picked(settings, "line", parts) else { return false };
    // No ring has a straight edge: with one picked, the parts need not be asked about every pick
    // (1.6 s for six picks on an 18-tube frame).
    let straight = |p: &Picked| p.edge && parts.get(p.part).and_then(|(_, body)| body.edge_curve(p.index)).is_some_and(|c| matches!(c.kind(), EdgeCurveKind::Line));
    if line.iter().any(straight) {
        return false;
    }
    // Every joint has to be a ring: one edge alone mostly says no already, and the others need not
    // be asked about (on a post picked edge by edge they were two thirds of the wait for its beads).
    if line.len() > 1
        && let Some(edge) = line.iter().position(|p| p.edge)
        && fillet_joints(&line[edge..=edge], parts).0.iter().any(|pick| !closed_joint(pick, parts))
    {
        return false;
    }
    let (picks, _) = fillet_joints(&line, parts);
    !picks.is_empty() && picks.iter().all(|pick| closed_joint(pick, parts))
}

/// Whether the joint `pick` names runs closed ([`ring_joint`]).
fn closed_joint(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    joint_faces(pick, parts).is_some_and(|(pair, on)| ring_joint(pair, on, parts).is_some())
}

/// The two points naming a fillet's joint, and for each the part, the face and the face's normal
/// it lies on.
fn joint_faces(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<([[f64; 3]; 2], [(usize, usize, [f64; 3]); 2])> {
    let pair = match *pick {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => corner_as_faces(q, parts)?,
    };
    Some((pair, [face_at(parts, pair[0])?, face_at(parts, pair[1])?]))
}

/// A point of face `face` of `body` at `p` (within `reach` of it) and the face's normal there.
fn on_face(body: &Body, face: usize, p: [f64; 3], reach: f64) -> Option<([f64; 3], [f64; 3])> {
    let v = body.point_lies_on_face(face, p.into(), reach).ok().flatten()?;
    let n = body.face_normal_at(face, v).ok().flatten()?;
    Some(([v.x, v.y, v.z], [n.x, n.y, n.z]))
}

/// The part and the face a point naming a joint lies on, and that face's normal there.
fn face_at(parts: &[(&str, &Body)], p: [f64; 3]) -> Option<(usize, usize, [f64; 3])> {
    for (i, (_, body)) in parts.iter().enumerate() {
        if let Some(f) = body.face_within(p.into(), 0.05).ok().flatten()
            && let Some((_, n)) = on_face(body, f, p, 0.1)
        {
            return Some((i, f, n));
        }
    }
    None
}

fn vadd(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vsub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vscale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn vunit(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(a, a).sqrt();
    (len > 1e-9).then(|| vscale(a, 1.0 / len))
}

/// The two points naming the inside corner at an edge picked at `q`: one on each face of the
/// edge, a little off it. `None` where the edge is not an inside corner of one part.
fn corner_as_faces(q: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    for (_, body) in parts {
        let adjacency = body.edge_faces_and_points();
        let near = adjacency
            .iter()
            .filter(|(fs, pts)| fs.len() == 2 && pts.len() >= 2)
            .map(|(fs, pts)| {
                let d = pts.windows(2).map(|w| to_segment(q, [[w[0].x, w[0].y, w[0].z], [w[1].x, w[1].y, w[1].z]])).fold(f64::INFINITY, f64::min);
                (d, fs)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((d, fs)) = near else { continue };
        // (an edge's point is read off its display polyline: a little off a curved edge)
        if d > 0.5 {
            continue;
        }
        let (f, g) = (fs[0] as usize, fs[1] as usize);
        let (Some((_, nf)), Some((_, ng))) = (on_face(body, f, q, 0.05), on_face(body, g, q, 0.05)) else { continue };
        // an inside corner: each face runs on from the edge the way the other one looks
        // (stepped along each face itself, so a corner far from square is found as well)
        let (Some(along_f), Some(along_g)) = (vunit(vsub(ng, vscale(nf, dot(nf, ng)))), vunit(vsub(nf, vscale(ng, dot(nf, ng))))) else { continue };
        let a = on_face(body, f, vadd(q, vscale(along_f, OFF_JOINT)), 0.05);
        let b = on_face(body, g, vadd(q, vscale(along_g, OFF_JOINT)), 0.05);
        if let (Some((a, _)), Some((b, _))) = (a, b) {
            return Some([a, b]);
        }
    }
    None
}

/// The same joint on the far side of the standing part: for the two points naming a joint (one
/// on each of its faces), the two points naming the corner behind the standing part. That part
/// is the one a line into it from its face comes out of at a face that stands on the other
/// part's face as well (a web on a plate, a plate lapped over another). `None` where there is
/// no such corner.
fn far_side(pair: [[f64; 3]; 2], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let _span = solidcraft_profile::span("weld", "far_side");
    let on = [face_at(parts, pair[0])?, face_at(parts, pair[1])?];
    // a round bar lying along a flat face: the joint on the bar's other side
    if let Some(far) = bar_other_side(pair, on, parts) {
        return Some(far);
    }
    for wall in [0, 1] {
        let base = 1 - wall;
        let (part, _, n) = on[wall];
        let (base_part, base_face, m) = on[base];
        let body = parts[part].1;
        let into = vscale(n, -1.0);
        let Ok(hits) = body.face_hits_by_ray(vadd(pair[wall], vscale(into, 0.01)), into) else { continue };
        let Some(hit) = hits.iter().find(|h| h.distance > 0.01) else { continue };
        let Some((h, out)) = on_face(body, hit.face, hit.point, 0.05) else { continue };
        // the standing part's other face looks the other way
        if dot(out, into) < 0.3 {
            continue;
        }
        // off that face, then down onto the other part's face
        let off = vadd(h, vscale(out, OFF_JOINT));
        let foot = vsub(off, vscale(m, dot(vsub(off, pair[base]), m)));
        let below = parts[base_part].1;
        let near = below.face_within(foot.into(), 0.05).ok().flatten().and_then(|f| on_face(below, f, foot, 0.1));
        // (a curved face runs on behind the standing part off its tangent plane: onto that face)
        let curved = || if below.planar_face(base_face).is_none() { on_face(below, base_face, foot, FAR_SNAP) } else { None };
        let Some((foot, _)) = near.or_else(curved) else { continue };
        let mut far = pair;
        far[wall] = h;
        far[base] = foot;
        return Some(far);
    }
    None
}

/// How far off a curved face the point behind the standing part may lie and still be put on it
/// (mm).
const FAR_SNAP: f64 = 2.0;

/// The joint on the other side of a round bar that lies along a flat face (a rod lying on a
/// plate): the two points naming the joint, mirrored in the plane through the bar's axis that
/// stands square on the face. `None` for any other joint, and where the mirrored points lie off
/// the joint's two faces.
fn bar_other_side(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, .. }) => (0, origin, axis),
        (FaceSurface::Cylinder { origin, axis, .. }, FaceSurface::Plane { .. }) => (1, origin, axis),
        _ => return None,
    };
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    // the bar lies along the face
    if dot(a, n).abs() >= 1e-6 {
        return None;
    }
    let across = vunit(cross(n, a))?;
    let mut far = pair;
    for i in [0, 1] {
        let mirrored = vsub(pair[i], vscale(across, 2.0 * dot(vsub(pair[i], o), across)));
        let (part, face, _) = on[i];
        let body = parts[part].1;
        // (a round face may be made of several pieces: the one the mirrored point lies on)
        let piece = body.face_within(mirrored.into(), 0.05).ok().flatten().unwrap_or(face);
        far[i] = on_face(body, piece, mirrored, 0.05)?.0;
    }
    Some(far)
}

/// A fillet's joint on the far side of the standing part ([`far_side`]).
fn far_pick(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FilletPick> {
    let pair = match *pick {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => corner_as_faces(q, parts)?,
    };
    far_side(pair, parts).map(FilletPick::Faces)
}

// Standard has no user-specified crown. Use a modest display rise tied
// to the requested size and let contact shoulders ease it down locally.
fn fillet_display_face(name: &str, size: FilletSize, h: f64) -> FilletFace {
    match name {
        "standard" | "" => {
            let a = match size {
                FilletSize::Throat(a) => a,
                FilletSize::Legs([x, y]) => x.min(y) / std::f64::consts::SQRT_2,
            };
            FilletFace::Convex { height: (0.10 * a).min(0.5) }
        }
        "convex" => FilletFace::Convex { height: h },
        "concave" => FilletFace::Concave { depth: h },
        _ => FilletFace::Flat,
    }
}

fn fillet_profile(s:&WeldSettings) -> Result<(FilletSize,FilletFace,bool)> {
    // the size the weld is given by (`size_by_leg`: z, else a), the other one when only it is saved
    let (z, a) = (s.size.get("z").map(|&z| FilletSize::Legs([z, z])), s.size.get("a").map(|&a| FilletSize::Throat(a)));
    // unequal legs: both given, or one given and the other the equal-leg size (z, or a·√2)
    let equal = s.size.get("z").copied().or(s.size.get("a").map(|a| a * std::f64::consts::SQRT_2));
    let size = match (s.size.get("z1").copied(), s.size.get("z2").copied(), equal) {
        (Some(z1), Some(z2), _) => FilletSize::Legs([z1, z2]),
        (Some(z1), None, Some(z2)) | (None, Some(z2), Some(z1)) => FilletSize::Legs([z1, z2]),
        _ => {
            let given = if s.size_by_leg { z.or(a) } else { a.or(z) };
            given.ok_or(WeldBuildRefusal::NoSize("a or z"))?
        }
    };
    let h = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    let standard = matches!(s.face.as_str(), "standard" | "");
    let face = fillet_display_face(&s.face, size, h);
    Ok((size,face,standard))
}

fn fillet_side(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, far: bool, contact: Option<&[ContactEdge]>, exterior_run: bool) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "fillet_side");
    if s.spans.is_some() && (contact.is_none() || s.both_sides || s.staggered) {
        return Err(WeldBuildRefusal::NotBuiltYet("a fillet weld's spans from the saved weld"));
    }
    let line = picked(s, "line", parts)?;
    // A resolved contact already names the seam. Reconstructing that seam from
    // click positions can pick a different face at a multi-member junction.
    let (picks, mut skipped) = if contact.is_some() { (Vec::new(), 0) } else { fillet_joints(&line, parts) };
    if contact.is_none() && picks.is_empty() {
        return Err(WeldBuildRefusal::Picks("a fillet needs an edge, or the two faces that meet in its corner"));
    }
    let (size,face,standard) = fillet_profile(s)?;
    // a run closed round its joint (a ring round a stud, a rod or a tube) has no ends to shape
    let closed = contact.is_none() && picks.iter().all(|pick| closed_joint(pick, parts));
    let end = match s.ends.as_str() {
        _ if closed => End::Square,
        "tapered" => End::Taper,
        "rounded" => End::Round,
        _ => End::Square,
    };
    if let Some(edges) = contact {
        let bodies: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
        let anchor = s.picks.get("start").and_then(|group| group.first())
            .and_then(|p| p.point.or(p.edge).or(p.face)).or_else(|| line.first().and_then(|p| p.at));
        let row = s.spans.as_ref().map(|spans| (spans, anchor));
        let made = display_fillets(&bodies, edges, size, face, standard, s.all_around, end, row, exterior_run).map_err(|why| {
            if !s.all_around {
                return KernelError::Failed(format!("contact fillet: {why}"));
            }
            let (runs, rejected) = contact_roots(&bodies, edges, true);
            let closed = runs.iter().filter(|(_, closed)| *closed).count();
            let roots = runs.iter().map(|(run, _)| run.len()).sum::<usize>();
            KernelError::Failed(format!(
                "contact fillet: {why} ({} contact edges, {roots} exterior roots in {} runs, {closed} closed, {} rejected edges)",
                edges.len(), runs.len(), rejected.len(),
            ))
        })?;
        // Local Test_Frame experiment only. Include the selected guide and
        // any omitted stretches in the probe log, never in saved records.
        if std::env::var_os("PG_FRAME_TRACE").is_some() {
            eprintln!("FRAME construction {:?} omissions {:?}", made.log, made.left_out);
        }
        let mut notices = Vec::new();
        if let FilletFace::Convex { height } = face {
            for (k, sections) in made.laid.iter().enumerate() {
                let width = sections.iter().map(|[_, a, b]| {
                    let d = vsub(*a, *b);
                    dot(d, d).sqrt()
                }).fold(f64::INFINITY, f64::min);
                let (limit, source) = crate::weld_fillet::convexity_limit(Family::of(&s.symbol_standard), level, width);
                if width.is_finite() && height > limit {
                    notices.push(WeldNotice::Fillet(crate::weld_fillet::FilletNotice::ConvexityPastStandard {
                        joint: k + 1, height, limit, source,
                    }));
                }
            }
        }
        if made.post_profile_limited { notices.push(WeldNotice::PostProfileLimited); }
        if let Some(peak_deg) = made.wide_opening_deg {
            notices.push(WeldNotice::WideContact { peak_deg });
        }
        if made.share < 1.0 {
            notices.push(WeldNotice::ContactLegLimited { share: made.share });
        }
        if !made.left_out.is_empty() {
            notices.push(WeldNotice::PicksSkipped { count: made.left_out.len() });
        }
        return Ok(BuiltWeld { bodies: made.beads, notices });
    }
    let mut order = named(&[&line]);
    // one part named: the parts touching the picks are the ones it is welded to
    if let [first] = order[..] {
        let points: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at).collect();
        let near = (0..parts.len())
            .filter(|&i| i != first)
            .map(|i| (points.iter().map(|&q| distance(parts[i].1, q)).fold(f64::INFINITY, f64::min), i))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if !line.iter().all(|p| p.edge)
            && let Some((_, i)) = near
        {
            order.push(i);
        }
    }
    // edges of one part only: the parts touching them are the ones it is welded to (an edge
    // where two separate parts meet names only the part it was clicked on)
    if let [first] = order[..]
        && line.iter().all(|p| p.edge)
    {
        let points: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at).collect();
        order.extend((0..parts.len()).filter(|&i| i != first && points.iter().any(|&q| distance(parts[i].1, q) <= BELOW_REACH)));
    }
    let one_pick = picks.len() == 1;
    // a weld on the stretch of its joint left where another part stands on it (T241: weld all
    // found joints): along that stretch only, which the gap builder takes as its joint; the
    // direct and kernel builds below run the whole edge, through the other part
    if s.stretch.is_some()
        && !far
        && let [a, b] = order[..]
    {
        let pair = [parts[a].1, parts[b].1];
        if matches!(size, FilletSize::Legs([z1, z2]) if z1 != z2) {
            return Err(WeldBuildRefusal::NotBuiltYet("unequal legs on a stretch of a joint"));
        }
        let joint = crate::weld_joints::joint_of(s, pair, DEFAULT_REACH_MM)?.ok_or(STRETCH_GONE)?;
        return fillet_apart(s, pair, &joint, size, face, level, STRETCH_GONE);
    }
    // a straight corner of two flat faces, a round part standing on a flat one, a flat face
    // along a cylinder: the bead made directly as an exact prism or ring with its flat, convex
    // or concave face, in a moment (no blend to build and certify)
    // (the joints it cannot make this way go on to the general builder below, the ones it can
    // are kept and given back with that builder's bead)
    let mut quick_bodies: Vec<Body> = Vec::new();
    let mut picks = picks;
    if matches!(end, End::Square) {
        let across = if far { picks.iter().map(|p| far_pick(p, parts)).collect::<Option<Vec<FilletPick>>>() } else { Some(picks.clone()) };
        if let Some(quick_picks) = across {
            let largest = match size {
                FilletSize::Legs([z1, z2]) => z1.max(z2),
                FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
            };
            let scaled = |k: f64| match size {
                FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
                FilletSize::Throat(a) => FilletSize::Throat(a * k),
            };
            // a leg longer than the thinner sheet is thick runs off the sheet's edge (a lap of
            // sheets): the joint made with the sheet's thickness as its size, and the user told
            let quick = |pick: &FilletPick| -> Option<(Body, f64)> {
                if let Some(body) = quick_fillet(pick, parts, size, face) {
                    return Some((body, 1.0));
                }
                let sheet = thinner_sheet(std::slice::from_ref(pick), parts).filter(|sheet| *sheet < largest)?;
                let k = sheet / largest;
                // (a throat's legs: the sheet's thickness itself, whatever the corner's angle)
                let fitted = match size {
                    FilletSize::Throat(_) => FilletSize::Legs([sheet; 2]),
                    FilletSize::Legs(_) => scaled(k),
                };
                quick_fillet(pick, parts, fitted, face).map(|body| (body, k))
            };
            let made: Vec<Option<(Body, f64)>> = quick_picks.iter().map(quick).collect();
            if made.iter().all(Option::is_some) || (!far && made.iter().any(Option::is_some)) {
                let (done, rest): (Vec<(FilletPick, Option<(Body, f64)>)>, Vec<(FilletPick, Option<(Body, f64)>)>) =
                    quick_picks.iter().copied().zip(made).partition(|(_, body)| body.is_some());
                let done_picks: Vec<FilletPick> = done.iter().map(|(pick, _)| *pick).collect();
                let share = done.iter().filter_map(|(_, made)| made.as_ref().map(|(_, k)| *k)).fold(1.0, f64::min);
                quick_bodies = done.into_iter().filter_map(|(_, made)| made.map(|(body, _)| body)).collect();
                let mut notices = Vec::new();
                if share < 1.0 {
                    notices.push(WeldNotice::SizeReduced { share });
                }
                if let Some(&deep) = s.size.get("s") {
                    match fused_roots(&done_picks, parts, &quick_bodies, scaled(share), deep, false) {
                        Ok(roots) => quick_bodies.extend(roots),
                        Err(notice) => notices.push(notice),
                    }
                }
                if rest.is_empty() {
                    if skipped > 0 {
                        notices.push(WeldNotice::PicksSkipped { count: skipped });
                    }
                    return Ok(BuiltWeld { bodies: quick_bodies, notices });
                }
                picks = rest.into_iter().map(|(pick, _)| pick).collect();
            }
        }
    }
    let attempt_face = |picks: &[FilletPick], size: FilletSize, other_side: bool, face: FilletFace| {
        fillet_weld(&FilletWeld {
            part: parts[order[0]].1,
            others: order[1..].iter().map(|&i| parts[i].1).collect(),
            picks: picks.to_vec(),
            size,
            face,
            other_side,
            spans: Vec::new(),
            ends: [end; 2],
            family: Family::of(&s.symbol_standard),
            level,
        })
    };
    let attempt_with = |picks: &[FilletPick], size: FilletSize, other_side: bool| attempt_face(picks, size, other_side, face);
    use crate::weld_fillet::FilletRefusal as R;
    // (an edge between two separate parts is already named by the two faces meeting there:
    // `fillet_joints`)
    // the other side: the corner on the far side of the standing part, where the parts make
    // one; else the kernel's own other side (a T of sheets: the second corner at one edge)
    let mut other_side = far;
    if far && let Some(across) = picks.iter().map(|p| far_pick(p, parts)).collect::<Option<Vec<FilletPick>>>() {
        picks = across;
        other_side = false;
    }
    let mut built = attempt_with(&picks, size, other_side);
    // a pick that names no corner is left out, as long as another one builds: the kernel says
    // which joint it is before it builds anything
    while picks.len() > 1
        && let Err(R::NoCorner { joint } | R::NoFace { joint } | R::FacesApart { joint }) = &built
    {
        let index = joint.saturating_sub(1);
        if index >= picks.len() {
            break;
        }
        picks.remove(index);
        skipped += 1;
        built = attempt_with(&picks, size, other_side);
    }
    let attempt = |size: FilletSize| attempt_with(&picks, size, other_side);
    // the joints made directly stand even where the rest make no bead
    if built.is_err() && !quick_bodies.is_empty() {
        return Ok(BuiltWeld { bodies: quick_bodies, notices: vec![WeldNotice::PicksSkipped { count: skipped + picks.len() }] });
    }
    // a convex face too high for a sharp corner's narrow face: the kernel names the highest crest
    // that fits ("the largest Sagitta that fits is 0.1"); built a little under it, the user told
    // (Q135)
    let mut lowered = None;
    let crest = match (&built, face) {
        (Err(e), FilletFace::Convex { height: asked }) => e.to_string().split("Sagitta that fits is ").nth(1).and_then(|rest| {
            let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            number.parse::<f64>().ok().map(|fits| (fits, asked))
        }),
        _ => None,
    };
    if let Some((fits, asked)) = crest
        && fits > 0.0
        && fits < asked
    {
        let height = 0.98 * fits;
        if let Ok(f) = attempt_face(&picks, size, other_side, FilletFace::Convex { height }) {
            built = Ok(f);
            lowered = Some(WeldNotice::FaceHeightReduced { asked, height });
        }
    }
    // a size that does not fit: the user is told which size was used
    let mut shrunk = None;
    // a size that does not fit the joint: the largest of a few smaller ones that does (weld
    // playground; the joint's own refusals, which the gap builder below takes, are kept)
    if matches!(&built, Err(e) if !matches!(e, R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) {
        let smaller = |k: f64| match size {
            FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
            FilletSize::Throat(a) => FilletSize::Throat(a * k),
        };
        // where the kernel says the largest leg that fits: that one, a little under
        let told = built.as_ref().err().and_then(|e| {
            let text = e.to_string();
            // the kernel names the size with a capital ("the largest Leg that fits is 3.2")
            let number: String = text.split("eg that fits is ").nth(1)?.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            number.parse::<f64>().ok().filter(|v| *v > 0.0)
        });
        let largest = match size {
            FilletSize::Legs([z1, z2]) => z1.max(z2),
            FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
        };
        // every try is a whole build (seconds on a ring): the one size the kernel names, else two
        let steps: Vec<f64> = match told {
            // where that limit is the thinner sheet's own thickness (a lap of sheets: a leg along
            // a sheet's edge is no longer than the sheet is thick), the thickness itself
            Some(leg) => match thinner_sheet(&picks, parts).filter(|t| *t <= leg && *t >= 0.9 * leg) {
                Some(sheet) => vec![sheet / largest, 0.98 * leg / largest],
                None => vec![0.98 * leg / largest],
            },
            None => vec![0.75, 0.5],
        };
        if let Some((k, fits)) = steps.into_iter().filter(|k| *k > 0.0 && *k < 1.0).find_map(|k| attempt(smaller(k)).ok().map(|f| (k, f))) {
            built = Ok(fits);
            shrunk = Some(k);
        }
    }
    match built {
        Ok(f) => {
            // a solid's edge has one corner: asked for its other side, it has none to give
            if far && f.notices.iter().any(|n| matches!(n, crate::weld_fillet::FilletNotice::OtherSideIsAnotherEdge { .. })) {
                return Err(WeldBuildRefusal::Picks("this joint has no other side: nothing stands behind the part picked"));
            }
            let mut notices: Vec<WeldNotice> = f.notices.into_iter().map(WeldNotice::Fillet).collect();
            notices.extend(lowered);
            if let Some(share) = shrunk {
                notices.push(WeldNotice::SizeReduced { share });
            }
            if skipped > 0 {
                notices.push(WeldNotice::PicksSkipped { count: skipped });
            }
            let mut bodies = vec![f.body];
            // deep penetration (s, larger than the throat): the metal fused past the corner
            if let Some(&deep) = s.size.get("s") {
                let k = shrunk.unwrap_or(1.0);
                let used = match size {
                    FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
                    FilletSize::Throat(a) => FilletSize::Throat(a * k),
                };
                let roots = if other_side {
                    Err(WeldNotice::PenetrationNotDrawn)
                } else {
                    fused_roots(&picks, parts, &bodies, used, deep, !matches!(end, End::Square))
                };
                match roots {
                    Ok(roots) => bodies.extend(roots),
                    Err(notice) => notices.push(notice),
                }
            }
            bodies.extend(quick_bodies);
            Ok(BuiltWeld { bodies, notices })
        }
        // two parts apart, one joint picked: the fillet across the gap between them (flat faces
        // only for now); the gap builder takes one joint, so more picks keep the refusal
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 2 && one_pick => {
            let pair = [parts[order[0]].1, parts[order[1]].1];
            if matches!(size, FilletSize::Legs([z1, z2]) if z1 != z2) {
                return Err(e.into());
            }
            let joints = find_joints(pair, DEFAULT_REACH_MM)?;
            let corner = nearest(&joints, Some(JointKind::InsideCorner), &line, order[0]);
            // picked where the parts are level with each other (a tube frame's flush sides): no
            // corner for a fillet to lie in, and the user is told which weld goes there
            let point = line.iter().find_map(|p| p.at);
            let off = |j: &FoundJoint| point.map_or(0.0, |q| to_segment(q, j.path));
            if let Some(flush) = nearest(&joints, Some(JointKind::Flush), &line, order[0])
                && corner.is_none_or(|c| off(flush) + 1.0 < off(c))
            {
                return Err(WeldBuildRefusal::Picks(
                    "the two parts are level with each other here (a flush joint), with no inside corner for a fillet: weld it as a butt weld",
                ));
            }
            let Some(joint) = corner else {
                return Err(e.into());
            };
            fillet_apart(s, pair, joint, size, face, level, e.into())
        }
        Err(e) => Err(e.into()),
    }
}

/// Look for the selected contact edges using the edge curves and trimmed support faces.
/// A sampled point at an edge's middle establishes which support to use there. The points
/// to either side can be on another support when the edge crosses a joint between parts.
fn contact_candidate<'a>(parts: &'a [(&str, &Body)]) -> impl Fn(usize, usize, Option<&Picked>) -> Option<(ContactEdge, bool)> + 'a {
    let bounds: Vec<_> = parts.iter().map(|(_, body)| body.exact_bounds().ok()).collect();
    let touches: Vec<_> = parts.iter().map(|(_, body)| crate::weld_touch::Touch::new(body)).collect();
    move |part: usize, edge: usize, selected: Option<&Picked>| {
        let body = parts.get(part)?.1;
        let faces = body.topology().edge_face_pair(edge)?;
        let curve = body.edge_curve(edge)?;
        let [a, b] = curve.interval();
        let quarter = curve.point(a + (b - a) * 0.25)?;
        let middle = curve.point(a + (b - a) * 0.50)?;
        let three_quarters = curve.point(a + (b - a) * 0.75)?;
        // The named face anchors the pick. An adjacent radius or another member can
        // carry the rest of this same edge. Do not extend a pick across empty space.
        let on_selected = |p: Vec3| {
            let s = selected?;
            parts.get(s.part)?.1.point_lies_on_face(s.index, p, TOUCH).ok().flatten()?;
            Some((0.0, s.part, s.index))
        };
        if selected.is_some() && [middle, quarter, three_quarters].into_iter().all(|p| on_selected(p).is_none()) {
            return None;
        }
        let support = |p: Vec3| {
            if let Some(hit) = on_selected(p) {
                return Some(hit);
            }
            let mut candidates = parts.iter().enumerate().filter(|(other, _)| *other != part).filter_map(|(other, _)| {
                if bounds[other].is_some_and(|b| {
                    p.x < b.min.x - TOUCH || p.x > b.max.x + TOUCH || p.y < b.min.y - TOUCH || p.y > b.max.y + TOUCH
                        || p.z < b.min.z - TOUCH || p.z > b.max.z + TOUCH
                }) {
                    return None;
                }
                touches[other].near(p, TOUCH).map(|(d, face)| (d, other, face))
            }).collect::<Vec<_>>();
            // A third member can cover the middle of a seam and be
            // numerically nearer there than the continuous seat. Rank
            // tied seats by how much of this same trim they support.
            if p == middle && candidates.len() > 1 {
                let nearest = candidates.iter().map(|x| x.0).fold(f64::INFINITY,f64::min);
                candidates.retain(|x| x.0 <= nearest+0.001);
                let probes = [0.0625,0.25,0.75,0.9375].map(|s| curve.point(a+s*(b-a)));
                let mut coverage = vec![0;parts.len()];
                for &(_,i,_) in &candidates {
                    coverage[i] = probes.iter().flatten().filter(|&&q| touches[i].near(q,TOUCH).is_some()).count();
                }
                candidates.sort_by(|x,y| coverage[y.1].cmp(&coverage[x.1])
                    .then_with(|| x.0.total_cmp(&y.0)).then_with(|| x.1.cmp(&y.1)));
                return candidates.first().copied();
            }
            candidates.into_iter().min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        };
        let (_, on, face) = support(middle)?;
        let shoulders = [support(quarter), support(three_quarters)];
        if shoulders.iter().all(Option::is_none) {
            return None;
        }
        let changes_support = shoulders.into_iter().flatten().any(|(_, p, f)| (p, f) != (on, face));
        let curved = changes_support || !matches!(curve.kind(), EdgeCurveKind::Line)
            || parts[on].1.planar_face(face).is_none() || faces.iter().any(|&f| body.planar_face(f as usize).is_none());
        Some((ContactEdge { part, edge, on }, curved))
    }
}

/// Find the exterior fillet runs of every member in a local joint. A window
/// selects whole runs, never clipped lengths. Keep separate wall owners so a
/// brace landing on a post cannot steal part of its rim. A mitre may appear
/// on both members with opposite parameter directions.
pub fn fillet_joint_roots(parts: &[(&str, &Body)], centre: [f64; 3], radius: f64) -> Vec<crate::weld_contact::Root> {
    let candidate = contact_candidate(parts);
    let bodies: Vec<_> = parts.iter().map(|p| p.1).collect();
    let near = |p| dot(vsub(p, centre), vsub(p, centre)) <= radius * radius;
    let mut roots = Vec::new();
    for (part, body) in bodies.iter().enumerate() {
        let edges: Vec<_> = (0..body.edge_count()).filter_map(|edge| Some(candidate(part, edge, None)?.0)).collect();
        let (runs, rejected) = contact_roots(&bodies, &edges, true);
        if std::env::var_os("PG_FRAME_TRACE").is_some() && !rejected.is_empty() {
            eprintln!("FRAME excluded {} {rejected:?}", parts[part].0);
        }
        for (run, _) in runs {
            if !run.iter().any(|r| near(r.out.0) || near(r.start)
                || body.edge_curve(r.edge).is_some_and(|c| c.interval().into_iter()
                    .any(|t| c.point(t).is_some_and(|p| near([p.x, p.y, p.z]))))) { continue; }
            for root in run {
                if !roots.iter().any(|other: &crate::weld_contact::Root| {
                    other.rest == root.below && other.below == root.rest
                        && same_trim(bodies[other.rest], other.edge, body, root.edge)
                }) {
                    roots.push(root);
                }
            }
        }
    }
    roots
}

/// Inspect selected runs after stock trimming and before union. The
/// Test_Frame probe needs all the other rims for cutter recognition,
/// without manufacturing and merging their deposits. Partial geometry
/// is never returned through build_weld or the editor.
#[doc(hidden)]
pub fn probe_contact_trims(s:&WeldSettings, parts:&[(&str,&Body)], runs:&[(usize,usize)]) -> Result<Vec<Body>> {
    let edges = contact_edges(&picked(s,"line",parts)?,parts,true,false)
        .ok_or(WeldBuildRefusal::Picks("missing contact picks"))?;
    Ok(joined_contacts(s,parts,level(s),&edges,None,Some(runs))?.bodies)
}

/// One run of a joint's roots along one member's rim.
struct JointRun {
    owner: usize,
    roots: Vec<crate::weld_contact::Root>,
    closed: bool,
    /// The edges of the run that were asked for and that no member before it has already.
    selected: Vec<ContactEdge>,
}

fn joint_runs(parents: &[&Body], edges: &[ContactEdge]) -> Vec<JointRun> {
    let mut used: Vec<ContactEdge> = Vec::new();
    let mut out = Vec::new();
    let groups: Vec<_> = edges.chunk_by(|a, b| a.part == b.part).collect();
    let read = solidcraft_kernel::map_on_threads(&groups, crate::weld_contact::contact_workers(), |group| contact_roots(parents, group, true));
    for (group, read) in groups.into_iter().zip(read) {
        let owner = group[0].part;
        let (runs, _) = read.unwrap_or_else(|| contact_roots(parents, group, true));
        for (run, closed) in runs {
            let selected: Vec<_> = run.iter().filter_map(|r| {
                let e = group.iter().find(|e| e.edge == r.edge)?;
                (!used.iter().any(|u| u.part == e.on && u.on == owner
                    && same_trim(parents[owner], e.edge, parents[u.part], u.edge))).then_some(*e)
            }).collect();
            if selected.is_empty() { continue; }
            used.extend_from_slice(&selected);
            out.push(JointRun { owner, roots: run, closed, selected });
        }
    }
    out
}

// Identify all the rims before cutting. A later branch can be the
// obstruction on the first one, independent of the order of selection.
fn joined_contacts(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, edges: &[ContactEdge],
    task:Option<&WeldTask>, probe:Option<&[(usize,usize)]>) -> Result<BuiltWeld> {
    use crate::weld_contact::CrossingTube;
    let trace = std::env::var_os("PG_FRAME_TRACE").is_some();
    let parents: Vec<_> = parts.iter().map(|p| p.1).collect();
    let mut result = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut branches = Vec::new();
    let mut tubes = Vec::new();
    for JointRun { owner, roots: run, closed, selected } in joint_runs(&parents, edges) {
        if closed && selected.len() == run.len()
            && let Some(wall) = CrossingTube::at_rim(parents[owner], &run) {
            let seats: Vec<_> = run.iter().map(|r| r.below).collect();
            tubes.push((owner, seats, wall));
        }
        branches.push(selected);
    }

    if let Some(wanted) = probe {
        branches.retain(|run| run.iter().any(|e| wanted.contains(&(e.part,e.edge))));
        if wanted.is_empty() || wanted.iter().any(|key| {
            !branches.iter().flatten().any(|e| (e.part,e.edge)==*key)
        }) {
            return Err(WeldBuildRefusal::Picks("missing requested trim branch"));
        }
    }
    let mut first_error = None;
    let mut deposits = Vec::new();
    let mut geometry = s.clone();
    // For an already resolved, continuous branch the only picks used
    // are its selected contact edges. Row/spans take a separate path.
    geometry.picks.clear();
    let model = task.map(|_| snapshot(parts));
    let active = || -> Result<()> {
        if task.is_some_and(|t| !t.current()) {
            return Err(KernelError::Failed("superseded weld preview".into()).into());
        }
        Ok(())
    };
    let build = |selected: &[ContactEdge]| -> Result<BuiltWeld> {
        active()?;
        let owner = selected[0].part;
        let label = format!("{} edge {}", parts[owner].0, selected[0].edge);
        let started = web_time::Instant::now();
        if trace {
            eprintln!("FRAME branch {} edges {:?}", parts[owner].0, selected.iter().map(|e| e.edge).collect::<Vec<_>>());
        }
        let cutters: Vec<_> = tubes.iter().filter(|(id,seats,_)| {
            *id!=owner && seats.contains(&owner) && selected.iter().any(|e| seats.contains(&e.on))
        }).cloned().collect();
        if let Some(task) = task && let Ok(cache) = task.edit.branches.lock()
            && let Some(entry) = cache.iter().find(|e| e.matches(parts,selected,&geometry,&cutters)) {
            if trace { eprintln!("FRAME reused {label}"); }
            return Ok(entry.built.clone());
        }
        let mut built = fillet_side(s, parts, level, false, Some(selected), true)?;
        if trace { eprintln!("FRAME fitted {label} in {:.1}s", started.elapsed().as_secs_f64()); }
        let order = stock_order(parts.len(),&cutters);
        let mut envelope = Vec::new();
        for bead in &mut built.bodies {
            active()?;
            let bounds = bead.exact_bounds()?;
            envelope.push((bounds.min,bounds.max));
            // Reuse the exact same edge evaluations until a cut changes
            // this solid. A cut invalidates both points and separations.
            let mut samples = None;
            let mut linear = None;
            let mut cleared = Vec::new();
            for &id in &order {
                active()?;
                let (name,stock) = parts[id];
                if !bounds_meet(bead, stock)? { continue; }
                let support = id == owner || selected.iter().any(|e| e.on == id);
                let points = samples.get_or_insert_with(|| boundary_points(bead).collect::<Vec<_>>());
                let checking = web_time::Instant::now();
                let hit = buried_sample(points,stock)?;
                if trace {
                    eprintln!("FRAME sample {label} vs {name} {} points {:.3}s",points.len(),checking.elapsed().as_secs_f64());
                }
                if hit.is_none() && (support || separated_by_stock_axis(bead,points,stock,&mut linear)
                    || solidcraft_kernel::interiors_disjoint(bead,stock)==Some(true)) { continue; }
                if trace { eprintln!("FRAME cut {label} by {name} sample {hit:.5?}"); }
                // A later tube can be coped onto an earlier one. Its
                // extended wall must not cut through that tube's bore.
                let tube = cutters.iter().find(|(part,_,_)| !support && *part==id);
                let seats: Vec<_> = cleared.iter().filter_map(|&(prev,seat)| {
                    tube?.1.contains(&prev).then_some(seat)
                }).collect();
                let cutting = web_time::Instant::now();
                *bead = trim_branch(bead, stock, tube.map(|t| t.2), &seats, hit.filter(|_| !support), trace)
                    .map_err(|e| KernelError::Failed(format!("cut by {name}: {e}")))?;
                if trace {
                    eprintln!("FRAME trim cost {label} by {name} {:.3}s",cutting.elapsed().as_secs_f64());
                }
                if let Some((_,_,wall)) = tube { cleared.push((id,*wall)); }
                samples = None;
                linear = None;
            }
        }
        if let (Some(task),Some(model)) = (task,&model)
            && let Ok(mut cache) = task.edit.branches.lock() {
            cache.retain(|entry| entry.selected!=selected);
            if cache.len()>=24 { cache.remove(0); }
            cache.push(CachedBranch { model:model.clone(), settings:geometry.clone(),
                selected:selected.to_vec(), tubes:cutters, envelope, built:built.clone() });
        }
        if trace { eprintln!("FRAME trimmed {label} in {:.1}s", started.elapsed().as_secs_f64()); }
        Ok(built)
    };

    // Bound the number of large kernel operations in flight. Join the
    // workers in selection order so the final Boolean order is stable.
    let lanes = if cfg!(target_arch="wasm32") { 1 } else {
        std::thread::available_parallelism().map_or(1,|n| n.get().min(2))
    };
    let mut source = 0usize;
    for batch in branches.chunks(lanes) {
        active()?;
        let (first,second) = if let [a,b] = batch {
            std::thread::scope(|scope| {
                let worker = std::thread::Builder::new().name("weld-branch".into())
                    .spawn_scoped(scope,|| build(b));
                let first = build(a);
                let second = match worker {
                    Ok(handle) => handle.join().unwrap_or_else(|_| Err(KernelError::Failed("weld branch worker panicked".into()).into())),
                    Err(_) => build(b),
                };
                (first,Some(second))
            })
        } else { (build(&batch[0]),None) };
        for (selected,outcome) in batch.iter().zip(std::iter::once(first).chain(second)) {
            let label = format!("{} edge {}",parts[selected[0].part].0,selected[0].edge);
            match outcome {
                Ok(built) => {
                    if built.bodies.is_empty() {
                        return Err(KernelError::Failed(format!("no weld left on {label}")).into());
                    }
                    result.notices.extend(built.notices);
                    for body in built.bodies {
                        let pieces = body.lumps()?;
                        if trace { eprintln!("FRAME pieces {label} {}",pieces.len()); }
                        let split = pieces.len()>1;
                        for piece in pieces {
                            // Unsplit bodies already passed checked_deposit
                            // and every subsequent cut checked its result.
                            if split { solidcraft_kernel::check_kept(&piece)?; }
                            deposits.push((source,label.clone(),piece));
                        }
                        source+=1;
                    }
                }
                Err(e) => {
                    let why = KernelError::Failed(format!("joint branch on {label}: {e}"));
                    if !trace { return Err(why.into()); }
                    eprintln!("FRAME branch FAIL {why}");
                    first_error.get_or_insert(why);
                }
            }
        }
    }
    if let Some(e) = first_error { return Err(e.into()); }
    if probe.is_some() {
        result.bodies = deposits.into_iter().map(|(_,_,body)| body).collect();
        return Ok(result);
    }

    let mut labels: Vec<String> = Vec::new();
    let mut sources = Vec::new();
    for (id,mut label,mut bead) in deposits {
        let mut source = Some(id);
        let mut i = 0;
        while i < result.bodies.len() {
            active()?;
            // Lumps from a single cut are already separate material
            // regions. Only reconsider them after a third bead joins.
            if source.is_some() && sources[i]==source { i+=1; continue; }
            let other = &result.bodies[i];
            if !bounds_meet(&bead, other)? { i += 1; continue; }
            if trace { eprintln!("FRAME union {label} with {}", labels[i]); }
            if let Some(joined) = join_deposits(&bead, other)
                .map_err(|e| KernelError::Failed(format!("union {label} with {}: {e}", labels[i])))? {
                result.bodies.swap_remove(i);
                sources.swap_remove(i);
                source = None;
                label.push_str(" + ");
                label.push_str(&labels.swap_remove(i));
                bead = joined;
                i = 0;
            } else {
                i += 1;
            }
        }
        sources.push(source);
        labels.push(label);
        result.bodies.push(bead);
    }
    if result.bodies.is_empty() { return Err(WeldBuildRefusal::Picks("no exterior fillet at the junction")); }
    Ok(result)
}

// A web coped onto the same post has a cylindrical seat coincident
// with the back of the bead. For that crossing use the actual opposite
// planes of the web and keep the coped seat out of the intersection.
fn crossing_web(bead: &Body, stock: &Body, hit: Vec3) -> Result<Option<Body>> {
    let mut planes = Vec::new();
    for i in 0..stock.face_count() {
        let Some(FaceSurface::Plane { point, normal }) = face_surface(stock,i) else { continue };
        let n = normal.vec();
        let distance = (point-hit).dot(n);
        if distance <= 0.0 { continue; }
        let foot = hit+n*distance;
        if stock.point_lies_on_face(i,foot,0.001)?.is_some() {
            planes.push((distance,n,foot));
        }
    }
    planes.sort_by(|a,b| a.0.total_cmp(&b.0));
    let Some(&(near,n,origin)) = planes.first() else { return Ok(None) };
    let Some(&(far,_,_)) = planes.iter().find(|(_,m,_)| n.dot(*m) < -1.0+1e-10) else { return Ok(None) };
    let width = near+far;
    let depth = |p: Vec3| {
        let d = (origin-p).dot(n);
        d.min(width-d)
    };
    // Neither an isolated planar face nor an extrapolation past the
    // web is a cutter. Check the removed side and the two new trims.
    let removed: Vec<_> = boundary_points(bead).filter(|&p| depth(p)>0.01).collect();
    if removed.is_empty() { return Ok(None); }
    for batch in removed.chunks(2048) {
        let outside: Vec<_> = batch.iter().copied().zip(stock.classify_points(batch)?)
            .filter_map(|(p,class)| (class != solidcraft_kernel::PointClass::Inside).then_some(p)).collect();
        if stock.points_within_faces(&outside,0.01)?.contains(&false) {
            return Ok(None);
        }
    }
    let seed = if n.x.abs()<0.8 { Vec3::new(1.0,0.0,0.0) } else { Vec3::new(0.0,1.0,0.0) };
    let Some(u) = n.cross(seed).normalized() else { return Ok(None) };
    let v = n.cross(u);
    let bounds = bead.exact_bounds()?;
    let half = (bounds.max-bounds.min).len()+width;
    let slab = solidcraft_kernel::box_solid([-half,-half,-width].into(),[half,half,0.0].into())?;
    let place = [[u.x,u.y,u.z,0.0],[v.x,v.y,v.z,0.0],[n.x,n.y,n.z,0.0],
        [origin.x,origin.y,origin.z,1.0]];
    let tool = solidcraft_kernel::transform_matrix(&slab,place)?;
    let Some(cut) = solidcraft_kernel::boolean(bead,&tool,BoolOp::Cut)? else { return Ok(None) };
    let rim: Vec<_> = boundary_points(&cut).filter(|&p| depth(p).abs()<=0.001).collect();
    if stock.points_within_faces(&rim,0.01)?.contains(&false) { return Ok(None); }
    Ok(Some(cut))
}

fn trim_branch(bead: &Body, stock: &Body, tube: Option<crate::weld_contact::CrossingTube>,
    seats: &[crate::weld_contact::CrossingTube], hit: Option<Vec3>, trace: bool) -> Result<Body> {
    let validate = |cut: Body| -> Result<Body> {
        solidcraft_kernel::check_kept(&cut)?;
        if let Some(hit) = buried_weld_point(&cut, stock)? {
            return Err(KernelError::Failed(format!("branch still enters stock at {hit:.5?}")).into());
        }
        Ok(cut)
    };
    if let Some(wall) = tube {
        match wall.cut(bead, stock, seats).and_then(|cut| validate(cut).map_err(|e| e.to_string())) {
            Ok(cut) => {
                if trace { eprintln!("FRAME trimmed by crossing tube wall"); }
                return Ok(cut);
            }
            Err(e) => if trace { eprintln!("FRAME crossing wall rejected, using trimmed stock: {e}"); },
        }
    }
    if tube.is_none() && let Some(p) = hit {
        match crossing_web(bead,stock,p).and_then(|cut| cut.map(validate).transpose()) {
            Ok(Some(cut)) => {
                if trace { eprintln!("FRAME trimmed by crossing web"); }
                return Ok(cut);
            }
            Err(e) if trace => eprintln!("FRAME web rejected, using trimmed stock: {e}"),
            _ => {}
        }
    }
    let cut = solidcraft_kernel::boolean(bead, stock, BoolOp::Cut)?
        .ok_or_else(|| KernelError::Failed("stock consumes entire branch".into()))?;
    validate(cut)
}

fn join_deposits(a: &Body, b: &Body) -> Result<Option<Body>> {
    let unite = |first: &Body, second: &Body| -> Result<Option<Body>> {
        let joined = solidcraft_kernel::boolean(first, second, BoolOp::Union)?
            .ok_or_else(|| KernelError::Failed("empty weld union".into()))?;
        solidcraft_kernel::check_kept(&joined)?;
        Ok((joined.lumps()?.len() == 1).then_some(joined))
    };
    // Imprinting is asymmetric. A refused merge can succeed with the
    // other operand as primary, with the same geometry and tolerance.
    unite(a,b).or_else(|first| {
        if solidcraft_kernel::interiors_disjoint(a,b) == Some(true) { return Ok(None); }
        unite(b,a).map_err(|second| KernelError::Failed(format!("{first}; reversed union: {second}")).into())
    })
}

pub(crate) fn boundary_points(bead: &Body) -> impl Iterator<Item=Vec3> + '_ {
    let vertices = (0..bead.topology().vertex_count()).filter_map(move |i| bead.vertex_point(i));
    let middles = (0..bead.edge_count()).filter_map(move |i| {
        let curve = bead.edge_curve(i)?;
        let [a,b] = curve.interval();
        curve.point(0.5*(a+b))
    });
    vertices.chain(middles)
}

// A diagonal tube's world box can enclose an unrelated bead. For a
// polyhedral bead its extreme projections occur at vertices. Compare
// with the entire stock's exact box in a frame aligned to its largest
// cylinder. Never infer separation just from sparse boundary samples.
fn separated_by_stock_axis(bead:&Body, points:&[Vec3], stock:&Body, linear:&mut Option<bool>) -> bool {
    if points.is_empty() || *linear==Some(false) { return false; }
    let Some((_,origin,axis)) = (0..stock.face_count()).filter_map(|i| {
        let FaceSurface::Cylinder { radius,origin,axis } = face_surface(stock,i)? else { return None };
        Some((radius,origin,axis.vec()))
    }).max_by(|a,b| a.0.total_cmp(&b.0)) else { return false };
    let centre = points.iter().fold(Vec3::ZERO,|sum,&q| sum+q)*(1.0/points.len() as f64);
    let delta = centre-origin;
    let Some(n) = (delta-axis*delta.dot(axis)).normalized() else { return false };
    let v = axis.cross(n);
    let matrix = [[n.x,v.x,axis.x,0.0],[n.y,v.y,axis.y,0.0],[n.z,v.z,axis.z,0.0],[0.0,0.0,0.0,1.0]];
    let Ok(b) = solidcraft_kernel::transform_matrix(stock,matrix).and_then(|body| body.exact_bounds()) else { return false };
    let outside = [(n,b.min.x,b.max.x),(v,b.min.y,b.max.y),(axis,b.min.z,b.max.z)].iter().any(|&(d,lo,hi)| {
        points.iter().all(|q| q.dot(d)>hi+TOUCH) || points.iter().all(|q| q.dot(d)<lo-TOUCH)
    });
    outside && *linear.get_or_insert_with(|| {
        (0..bead.topology().vertex_count()).all(|i| bead.vertex_point(i).is_some())
            && (0..bead.face_count()).all(|i| matches!(face_surface(bead,i),Some(FaceSurface::Plane { .. })))
            && (0..bead.edge_count()).all(|i| bead.edge_curve(i).is_some_and(|e| matches!(e.kind(),EdgeCurveKind::Line)))
    })
}

// Sample actual topology, including the interiors of curved rails. An
// edge can travel through stock with both vertices on its boundary.
pub(crate) fn buried_weld_point(bead: &Body, stock: &Body) -> Result<Option<Vec3>> {
    buried_sample(&boundary_points(bead).collect::<Vec<_>>(),stock)
}

fn buried_sample(samples:&[Vec3],stock:&Body) -> Result<Option<Vec3>> {
    let bounds = stock.exact_bounds()?;
    let inside_box = |q: &Vec3| q.x > bounds.min.x && q.x < bounds.max.x
        && q.y > bounds.min.y && q.y < bounds.max.y && q.z > bounds.min.z && q.z < bounds.max.z;
    let points: Vec<_> = samples.iter().copied().filter(inside_box).collect();
    for batch in points.chunks(2048) {
        let inside: Vec<_> = batch.iter().copied().zip(stock.classify_points(batch)?)
            .filter_map(|(p,class)| (class == solidcraft_kernel::PointClass::Inside).then_some(p)).collect();
        let near = stock.points_within_faces(&inside, 0.01)?;
        for (q, on_surface) in inside.into_iter().zip(near) {
            if !on_surface && !confirmed_exterior(stock,q)? {
                return Ok(Some(q));
            }
        }
    }
    Ok(None)
}

/// Resolve a disputed inside sample on a coped member. Require an
/// outward normal at the nearest point and three independent even ray
/// counts. Tangencies and edge hits are inconclusive, never clearance.
pub fn confirmed_exterior(stock: &Body, q: Vec3) -> solidcraft_kernel::Result<bool> {
    let Some((_, face)) = stock.nearest_face(q) else { return Ok(false) };
    let p = [q.x,q.y,q.z];
    let Some(hit) = stock.closest_to_point(&[face], &[], p)? else { return Ok(false) };
    let foot = Vec3::from(hit.to);
    let Some(n) = stock.face_normal_at(face, foot)? else { return Ok(false) };
    if (q-foot).dot(n) <= 0.0 { return Ok(false); }
    for dir in [[1.0,0.371,-0.529],[-0.427,1.0,0.233],[0.173,-0.619,1.0]] {
        let hits = stock.face_hits_by_ray(p, dir)?;
        if hits.len()%2 != 0 || hits.windows(2).any(|w| (w[0].distance-w[1].distance).abs() < 1e-6) {
            return Ok(false);
        }
        for h in hits {
            let Some(normal) = stock.face_normal_at(h.face, h.point.into())? else { return Ok(false) };
            if normal.dot(Vec3::from(dir)).abs() < 1e-6 { return Ok(false); }
        }
    }
    Ok(true)
}

fn bounds_meet(a: &Body, b: &Body) -> Result<bool> {
    let (a, b) = (a.exact_bounds()?, b.exact_bounds()?);
    let d = a.max.min(b.max) - a.min.max(b.min);
    Ok(d.x >= 0.0 && d.y >= 0.0 && d.z >= 0.0)
}

fn same_trim(a: &Body, i: usize, b: &Body, j: usize) -> bool {
    let (Some(a), Some(b)) = (a.edge_curve(i), b.edge_curve(j)) else { return false };
    let ([s, t], [u, v]) = (a.interval(), b.interval());
    [false, true].into_iter().any(|reverse| (0..=4).all(|k| {
        let f = f64::from(k) / 4.0;
        let g = if reverse { 1.0 - f } else { f };
        matches!((a.point(s + f*(t-s)), b.point(u + g*(v-u))), (Some(p), Some(q)) if (p-q).len() <= TOUCH)
    }))
}

fn contact_edges(line: &[Picked], parts: &[(&str, &Body)], all_around: bool, draft:bool) -> Option<Vec<ContactEdge>> {
    let candidate = contact_candidate(parts);

    let picks: Vec<_> = line.iter().filter(|p| p.edge).collect();
    let mut seeds: Vec<_> = if picks.len()>=8 {
        let workers = crate::weld_contact::contact_workers();
        solidcraft_kernel::map_on_threads(&picks,workers,|p| candidate(p.part,p.index,None))
            .into_iter().zip(picks)
            .map(|(result,p)| result.unwrap_or_else(|| candidate(p.part,p.index,None)))
            .collect::<Option<_>>()?
    } else {
        picks.into_iter().map(|p| candidate(p.part,p.index,None)).collect::<Option<_>>()?
    };
    let faces: Vec<_> = line.iter().filter(|p| !p.edge).collect();
    match faces[..] {
        [] => {}
        [a, b] if a.part != b.part => {
            // At a cope both parts can have a coincident trim. Only the edge
            // whose rising wall is the picked face identifies this fillet.
            let bodies: Vec<_> = parts.iter().map(|(_, body)| *body).collect();
            let edges = [(a, b), (b, a)].into_iter().find_map(|(rest, below)| {
                let top = parts.get(rest.part)?.1.topology();
                // Use the same incidence query as the edge picker. A trimmed
                // cylinder can have several loops and repeated seam uses.
                let edges: Vec<_> = (0..top.edge_count())
                    .filter(|&edge| top.edge_face_pair(edge).is_some_and(|pair| pair.contains(&(rest.index as u32))))
                    .filter_map(|edge| candidate(rest.part, edge, Some(below)))
                    .filter(|(e, _)| {
                        let (runs, _) = contact_roots(&bodies, std::slice::from_ref(e), false);
                        runs.iter().any(|(run, _)| run.iter().any(|root| root.wall == rest.index))
                    })
                    .collect();
                (!edges.is_empty()).then_some(edges)
            })?;
            seeds.extend(edges);
        }
        _ => return None,
    }
    seeds.sort_by_key(|(e, _)| (e.part, e.edge));
    seeds.dedup_by_key(|(e, _)| (e.part, e.edge));
    if all_around {
        let touches: Vec<_> = parts.iter().map(|(_, body)| crate::weld_touch::Touch::new(body)).collect();
        let mut by_part: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (e, _) in &seeds {
            by_part.entry(e.part).or_default().push(e.edge);
        }
        for (part, selected) in by_part {
            let body = parts.get(part)?.1;
            let top = body.topology();
            let points: Vec<_> = (0..top.vertex_count()).map(|v| body.vertex_point(v)).collect();
            let mut ordered: Vec<_> = points.iter().enumerate().filter_map(|(v, &p)| p.map(|point| (point, v))).collect();
            ordered.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x));
            // Some bounded faces keep separate vertex records at the same seam endpoint.
            // Match the root builder's positional tolerance as well as topological identity.
            let connected_vertices = |vertex: usize| {
                let mut connected = vec![vertex];
                if let Some(p) = points.get(vertex).copied().flatten() {
                    let start = ordered.partition_point(|(q, _)| q.x < p.x - TOUCH);
                    let end = ordered.partition_point(|(q, _)| q.x <= p.x + TOUCH);
                    if let Some(near) = ordered.get(start..end) {
                        connected.extend(near.iter().filter_map(|&(q, other)| {
                            let d = [p.x - q.x, p.y - q.y, p.z - q.z];
                            (other != vertex && dot(d, d) <= TOUCH * TOUCH).then_some(other)
                        }));
                    }
                }
                connected
            };
            let mut incident = vec![Vec::new(); top.vertex_count()];
            for edge in 0..top.edge_count() {
                for v in top.edge_vertices(edge).into_iter().flatten() {
                    if let Some(edges) = incident.get_mut(v as usize) {
                        edges.push(edge);
                    }
                }
            }
            let mut seen = vec![false; top.edge_count()];
            for &edge in &selected {
                *seen.get_mut(edge)? = true;
            }
            let mut pending = selected;
            while let Some(edge) = pending.pop() {
                for v in top.edge_vertices(edge).into_iter().flatten().flat_map(|v| connected_vertices(v as usize)) {
                    for &next in incident.get(v).into_iter().flatten() {
                        if let Some(walked) = seen.get_mut(next)
                            && !std::mem::replace(walked, true)
                            && let Some(contact) = candidate(part, next, None)
                            // an edge inside the contact leads through the part to its other side
                            && !crate::weld_contact::inside_contact(body, next, |p| touches.iter().enumerate().any(|(i, t)| i != part && t.near(p, TOUCH).is_some()))
                        {
                            seeds.push(contact);
                            pending.push(next);
                        }
                    }
                }
            }
        }
    }
    seeds.sort_by_key(|(e, _)| (e.part, e.edge));
    // A flat seed can be part of a curved run. Classify the whole connected selection so an
    // All around pick takes the same path wherever it starts. A junction with multiple
    // owners needs joint trimming even when all of its roots are straight.
    let junction = all_around && seeds.first().zip(seeds.last()).is_some_and(|(a, b)| a.0.part != b.0.part);
    (draft || junction || seeds.iter().any(|(_, curved)| *curved)).then(|| seeds.into_iter().map(|(edge, _)| edge).collect())
}

/// The fillet along `joint` between the two parts `pair`, by the gap builder: equal legs only.
/// `refusal` for a joint it cannot take (faces not planar, or parallel).
fn fillet_apart(
    s: &WeldSettings,
    pair: [&Body; 2],
    joint: &FoundJoint,
    size: FilletSize,
    face: FilletFace,
    level: Level,
    refusal: WeldBuildRefusal,
) -> Result<BuiltWeld> {
    let legs = match size {
        FilletSize::Legs([z, _]) => z,
        // the throat's equal legs at the corner's own angle θ, as the direct build takes them:
        // (a + a concave face's depth) / cos(θ / 2) (a·√2 only at 90°; a sloped frame member
        // stands at 30-60°)
        FilletSize::Throat(a) => {
            let normal = |f: crate::weld_joints::PartFace| pair[f.part].face_plane_normal(f.face).ok().flatten().map(|n| n.value);
            let [on, rising] = joint.faces;
            let (Some(n), Some(m)) = (normal(on), normal(rising)) else {
                return Err(refusal);
            };
            // the outward normals open by 180° less θ: cos(θ / 2) = √((1 - n·m) / 2)
            let half = ((1.0 - dot(n, m)) / 2.0).max(0.0).sqrt();
            if half < 1e-6 {
                return Err(refusal);
            }
            let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
            (a + dip) / half
        }
    };
    let options = FillOptions { face: contour(s), second_face: None, depth: None };
    let mut reduced = Vec::new();
    let f = match (fillet_weld_between(pair, joint, legs, &options, s, level), options.face) {
        // a convex face too high for a sharp corner's narrow face: built at the height that
        // fits, the user told (Q135)
        (Err(crate::weld_fillet_apart::FilletRefusal::Fill { fit: Some(height), .. }), Contour::Convex { height: asked }) if height > 0.0 && height < asked => {
            reduced.push(WeldNotice::FaceHeightReduced { asked, height });
            fillet_weld_between(pair, joint, legs, &FillOptions { face: Contour::Convex { height }, ..options }, s, level)?
        }
        (built, _) => built?,
    };
    let mut notices: Vec<WeldNotice> = f.notices.into_iter().map(WeldNotice::FilletApart).collect();
    notices.extend(reduced);
    if matches!(s.ends.as_str(), "tapered" | "rounded") {
        notices.push(WeldNotice::Curved("The ends are drawn square on this joint. Pick its edge, not a face, with one bead on the arrow side, to taper or round them.".to_owned()));
    }
    Ok(BuiltWeld { bodies: vec![f.body], notices })
}

/// The joints a fillet's picks name, and how many picks name none. An edge is its own part's
/// inside corner, else the joint with the part beside it. Faces pair up wherever two of them
/// meet in a corner, in any order; a face left over is the joint it makes with the part beside
/// it. The same joint named twice counts once.
fn fillet_joints(line: &[Picked], parts: &[(&str, &Body)]) -> (Vec<FilletPick>, usize) {
    let _span = solidcraft_profile::span("weld", "fillet_joints");
    let mut joints: Vec<FilletPick> = Vec::new();
    let mut seen: Vec<[(usize, usize); 2]> = Vec::new();
    let mut dropped = 0;
    let mut add = |pick: FilletPick, pair: Option<[[f64; 3]; 2]>| {
        let key = pair.and_then(|p| Some([face_at(parts, p[0])?, face_at(parts, p[1])?])).map(|[a, b]| {
            let mut key = [(a.0, a.1), (b.0, b.1)];
            key.sort_unstable();
            key
        });
        if let Some(key) = key {
            if seen.contains(&key) {
                return;
            }
            seen.push(key);
        }
        joints.push(pick);
    };
    for p in line.iter().filter(|p| p.edge) {
        let Some(q) = p.at else {
            dropped += 1;
            continue;
        };
        match (corner_as_faces(q, parts), edge_as_faces(p, parts)) {
            (Some(pair), _) => add(FilletPick::Edge(q), Some(pair)),
            (None, Some(pair)) => add(FilletPick::Faces(pair), Some(pair)),
            // (left to the builder, which knows more corners than are read here)
            (None, None) => add(FilletPick::Edge(q), None),
        }
    }
    let faces: Vec<(&Picked, [f64; 3])> = line.iter().filter(|p| !p.edge).filter_map(|p| Some((p, p.at?))).collect();
    let mut used = vec![false; faces.len()];
    for i in 0..faces.len() {
        for j in i + 1..faces.len() {
            if let Some(pair) = faces_meet(faces[i], faces[j], parts) {
                used[i] = true;
                used[j] = true;
                add(FilletPick::Faces(pair), Some(pair));
            }
        }
    }
    let left: Vec<(&Picked, [f64; 3])> = faces.iter().zip(&used).filter(|(_, used)| !**used).map(|(face, _)| *face).collect();
    match left[..] {
        // two faces of two parts that meet at no edge: one joint all the same (parts standing
        // apart, a round bar lying on a plate), for the builders that take such a joint
        [(a, at_a), (b, at_b)] if a.part != b.part => add(FilletPick::Faces([at_a, at_b]), None),
        _ => {
            for &(p, at) in &left {
                match face_as_faces(p, at, parts) {
                    Some(pair) => add(FilletPick::Faces(pair), Some(pair)),
                    None => dropped += 1,
                }
            }
        }
    }
    (joints, dropped)
}

/// Whether two picked faces make an inside corner, as the two points naming that joint. Faces of
/// one part: they share an edge that is an inside corner. Faces of two parts: an edge of one lies
/// on the other.
fn faces_meet(a: (&Picked, [f64; 3]), b: (&Picked, [f64; 3]), parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let ((pa, qa), (pb, qb)) = (a, b);
    if pa.part == pb.part {
        if pa.index == pb.index {
            return None;
        }
        let (fa, fb) = (pa.index as u32, pb.index as u32);
        return parts[pa.part]
            .1
            .edge_faces_and_points()
            .iter()
            .filter(|(faces, points)| faces.contains(&fa) && faces.contains(&fb) && !points.is_empty())
            .find_map(|(_, points)| {
                let middle = points[points.len() / 2];
                corner_as_faces([middle.x, middle.y, middle.z], parts)
            })
            .map(|_| [qa, qb]);
    }
    let lies = |x: &Picked, y: &Picked| {
        let face = x.index as u32;
        parts[x.part].1.edge_faces_and_points().iter().filter(|(faces, _)| faces.contains(&face)).any(|(_, points)| {
            !points.is_empty() && points.iter().all(|v| parts[y.part].1.point_lies_on_face(y.index, *v, TOUCH).ok().flatten().is_some())
        })
    };
    (lies(pa, pb) || lies(pb, pa)).then_some([qa, qb])
}

/// A fillet's section with straight legs: the root, the two toes, and its face between the toes.
/// `None` where the face cannot be built ([`faced_section`]).
pub(crate) fn straight_section(root: Vec2, toes: [Vec2; 2], face: FilletFace) -> Option<Region2> {
    if matches!(face, FilletFace::Flat) {
        let mut corners = [root, toes[0], toes[1]];
        // counter-clockwise
        let area = (corners[1].x - corners[0].x) * (corners[2].y - corners[0].y) - (corners[2].x - corners[0].x) * (corners[1].y - corners[0].y);
        if area < 0.0 {
            corners.swap(1, 2);
        }
        return Some(Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() });
    }
    faced_section(root, toes, [vec![Seg2::Line { a: toes[0], b: root }], vec![Seg2::Line { a: toes[1], b: root }]], face)
}

/// A fillet's section between two walls, each a chain of lines and arcs from its toe down to
/// the root (in the section's coordinates; `root`: a point at the walls' far ends), closed
/// between the toes by its face: flat, or an arc `height` over or `depth` under the chord from
/// toe to toe, as the kernel's bead has it. `None` where the kernel's fill refuses the face (a
/// convex one past half a circle, a concave one that reaches a wall).
pub(crate) fn faced_section(root: Vec2, toes: [Vec2; 2], walls: [Vec<Seg2>; 2], face: FilletFace) -> Option<Region2> {
    let contour = match face {
        FilletFace::Flat => Contour::Flat,
        FilletFace::Convex { height } => Contour::Convex { height },
        FilletFace::Concave { depth } => Contour::Concave { depth },
    };
    // the fill takes its walls left and right of the chord from toe to toe, the root below it:
    // the toe whose turn to the other toe has the root on its right goes first
    let turn = (toes[1].x - toes[0].x) * (root.y - toes[0].y) - (toes[1].y - toes[0].y) * (root.x - toes[0].x);
    let [first, second] = walls;
    let (left, right) = if turn < 0.0 { (first, second) } else { (second, first) };
    let options = FillOptions { face: contour, second_face: None, depth: None };
    fill_channel(&left, &right, None, &options).ok()?.ok().map(|fill| fill.region)
}

/// A joint that runs closed: a round part standing square on a flat face (a stud, a rod or a
/// tube on a plate, a pin in a hole's mouth), the two meeting all the way round its foot.
struct Ring {
    /// The flat face's normal.
    n: [f64; 3],
    /// Where the round part's axis meets the flat face's plane.
    centre: [f64; 3],
    radius: f64,
    /// 1 round a bar or a tube's outside (the bead lies outside the circle), -1 on a hole's wall.
    out: f64,
    /// Two directions in the flat face, square to each other.
    y: [f64; 3],
    z: [f64; 3],
}

/// The ring the joint named by `pair` (its two points, each on the part, face and normal `on`)
/// runs along; `None` for any other joint, and where the parts do not meet all the way round.
fn ring_joint(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Ring> {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius }) => (0, origin, axis, radius),
        (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => (1, origin, axis, radius),
        _ => return None,
    };
    let round = 1 - flat;
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    // the cylinder stands square on the face
    if dot(a, n).abs() < 1.0 - 1e-6 || radius <= 1e-6 {
        return None;
    }
    // where its axis meets the face's plane
    let centre = vadd(o, vscale(a, dot(vsub(pair[flat], o), n) / dot(a, n)));
    // out from the axis for a bar or a tube's outside, in towards it for a hole's wall
    let v = vsub(pair[round], centre);
    let out = if dot(on[round].2, vsub(v, vscale(n, dot(v, n)))) >= 0.0 { 1.0 } else { -1.0 };
    let y = vunit(cross(n, [1.0, 0.0, 0.0])).or_else(|| vunit(cross(n, [0.0, 1.0, 0.0])))?;
    let z = cross(n, y);
    let touches = |i: usize, p: [f64; 3]| {
        parts[on[i].0].1.point_lies_on_face(on[i].1, p.into(), TOUCH).ok().flatten().is_some()
    };
    // all the way round: the parts meet
    for k in 0..8 {
        let angle = std::f64::consts::TAU * f64::from(k) / 8.0;
        let radial = vadd(vscale(y, angle.cos()), vscale(z, angle.sin()));
        let foot = vadd(centre, vscale(radial, radius));
        if !touches(flat, vadd(foot, vscale(radial, out * 0.02))) || !touches(round, vadd(foot, vscale(n, 0.02))) {
            return None;
        }
    }
    Some(Ring { n, centre, radius, out, y, z })
}

/// A fillet made directly, where its joint is simple enough to need no blend: a prism along a
/// straight corner of two flat faces, a ring round a cylinder standing square on a flat face (a
/// tube or a round bar on a plate, a pin in a hole's mouth), a prism along the straight corner
/// of a flat face and a cylinder that lies along it ([`lying_fillet`]). The face flat, convex or
/// concave; square ends. Each leg must lie on its part all along, and the faces must meet;
/// `None` otherwise (a leg past its face, a gap, any other joint), which leaves the joint to the
/// general builder.
fn quick_fillet(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    let _span = solidcraft_profile::span("weld", "quick_fillet");
    let (pair, on) = joint_faces(pick, parts)?;
    let body = |i: usize| parts[on[i].0].1;
    // whether a point lies on part `i` of the joint
    let touches = |i: usize, p: [f64; 3]| body(i).face_within(p.into(), TOUCH).ok().flatten().is_some();
    // a concave face dips towards the root: a throat's legs are that much longer (as the
    // kernel's bead sizes them)
    let dip = match face {
        FilletFace::Concave { depth } => depth,
        _ => 0.0,
    };
    let (first, second) = (face_surface(body(0), on[0].1)?, face_surface(body(1), on[1].1)?);
    match (first, second) {
        (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => {
            let (na, nb) = (on[0].2, on[1].2);
            let along = vunit(cross(na, nb))?;
            let ta = vunit(vsub(nb, vscale(na, dot(na, nb))))?;
            let tb = vunit(vsub(na, vscale(nb, dot(na, nb))))?;
            let slope = dot(ta, nb);
            if slope < 1e-6 {
                return None;
            }
            let root = vadd(pair[0], vscale(ta, dot(vsub(pair[1], pair[0]), nb) / slope));
            let half = ((1.0 + dot(ta, tb)) / 2.0).max(0.0).sqrt();
            let [z1, z2] = match size {
                FilletSize::Legs(legs) => legs,
                FilletSize::Throat(_) if half < 1e-6 => return None,
                FilletSize::Throat(a) => [(a + dip) / half; 2],
            };
            // how far along the corner each face has an edge lying in it
            let span = |i: usize| -> Option<(f64, f64)> {
                let face = on[i].1 as u32;
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for (faces, points) in body(i).edge_faces_and_points() {
                    if !faces.contains(&face) || points.len() < 2 {
                        continue;
                    }
                    let places: Vec<(f64, f64)> = points
                        .iter()
                        .map(|p| {
                            let v = vsub([p.x, p.y, p.z], root);
                            let t = dot(v, along);
                            let off = vsub(v, vscale(along, t));
                            (t, dot(off, off).sqrt())
                        })
                        .collect();
                    if places.iter().all(|(_, off)| *off <= TOUCH) {
                        for (t, _) in places {
                            lo = lo.min(t);
                            hi = hi.max(t);
                        }
                    }
                }
                (hi - lo > 0.1).then_some((lo, hi))
            };
            // the corner is as long as both faces reach along it (a face the corner crosses the
            // middle of, a plate's top under a standing plate, has no edge there)
            let (from, to) = match (span(0), span(1)) {
                (Some(a), Some(b)) => (a.0.max(b.0), a.1.min(b.1)),
                (Some(one), None) | (None, Some(one)) => one,
                (None, None) => return None,
            };
            if to - from <= 0.1 {
                return None;
            }
            // the faces meet, and each leg lies on its part, at both ends and in the middle
            for t in [from + 0.05, (from + to) / 2.0, to - 0.05] {
                let at = vadd(root, vscale(along, t));
                let on_both = touches(0, vadd(at, vscale(ta, 0.02))) && touches(1, vadd(at, vscale(tb, 0.02)));
                if !on_both || !touches(0, vadd(at, vscale(ta, z1 * 0.98))) || !touches(1, vadd(at, vscale(tb, z2 * 0.98))) {
                    return None;
                }
            }
            // the section: x up the first face from the corner
            let y = cross(along, ta);
            let toes = [Vec2::new(z1, 0.0), Vec2::new(z2 * dot(tb, ta), z2 * dot(tb, y))];
            let region = straight_section(Vec2::new(0.0, 0.0), toes, face)?;
            let frame = Plane { origin: Vec3::from(root), x: Vec3::from(ta), y: Vec3::from(y) };
            extrude_planar_regions(&frame, &[region], from, to).ok()
        }
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius })
        | (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => {
            let flat = usize::from(!matches!(first, FaceSurface::Plane { .. }));
            let round = 1 - flat;
            let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
            // a cylinder lying along the face: a straight corner, the same section all along
            if dot(a, on[flat].2).abs() < 1e-6 {
                return lying_fillet(pair, on, parts, flat, (o, a, radius), size, face);
            }
            // a cylinder standing square on the face: a ring
            let ring = ring_joint(pair, on, parts)?;
            let legs = match size {
                FilletSize::Legs(legs) => legs,
                FilletSize::Throat(a) => [(a + dip) * std::f64::consts::SQRT_2; 2],
            };
            let (on_flat, on_round) = (legs[flat], legs[round]);
            // on a hole's wall the bead, with its convex face, stays off the axis
            let high = match face {
                FilletFace::Convex { height } => height,
                _ => 0.0,
            };
            if ring.out < 0.0 && on_flat + high >= ring.radius {
                return None;
            }
            // all the way round: each leg lies on its part
            for k in 0..8 {
                let angle = std::f64::consts::TAU * f64::from(k) / 8.0;
                let radial = vadd(vscale(ring.y, angle.cos()), vscale(ring.z, angle.sin()));
                let foot = vadd(ring.centre, vscale(radial, ring.radius));
                if !touches(flat, vadd(foot, vscale(radial, ring.out * on_flat * 0.98)))
                    || !touches(round, vadd(foot, vscale(ring.n, on_round * 0.98)))
                {
                    return None;
                }
            }
            // the section: x up the axis from the face, y the distance from the axis
            let toes = [Vec2::new(0.0, ring.radius + ring.out * on_flat), Vec2::new(on_round, ring.radius)];
            let region = straight_section(Vec2::new(0.0, ring.radius), toes, face)?;
            let frame = Plane { origin: Vec3::from(ring.centre), x: Vec3::from(ring.n), y: Vec3::from(ring.y) };
            let mut made = revolve(&frame, &[region], Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), std::f64::consts::TAU).ok()?;
            match (made.pop(), made.is_empty()) {
                (Some(ring), true) => Some(ring),
                _ => None,
            }
        }
        _ => None,
    }
}

/// How far apart a flat face and a cylinder that only touches it are where the section of the
/// fillet between them starts (mm): they meet at no angle, so the section has no sharp root.
const ROOT_GAP: f64 = 0.02;

/// A fillet made directly along the straight corner between a flat face and a cylinder that
/// lies along it (its axis `axis` through `o`, parallel to the face): a round bar lying on a
/// plate, a sheet's straight end on a curved sheet, a web standing along a pipe. The section is
/// the same all along, so it is extruded: the leg on the flat face (`flat`: which of the
/// joint's two faces it is), the leg on the cylinder measured along its arc, and the face.
/// The side of the cylinder is the one the flat face was picked on. `None` where the two do not
/// meet, a leg runs off its part, or the face cannot be built.
fn lying_fillet(
    pair: [[f64; 3]; 2],
    on: [(usize, usize, [f64; 3]); 2],
    parts: &[(&str, &Body)],
    flat: usize,
    (o, axis, radius): ([f64; 3], [f64; 3], f64),
    size: FilletSize,
    face: FilletFace,
) -> Option<Body> {
    let round = 1 - flat;
    let body = |i: usize| parts[on[i].0].1;
    let touches = |i: usize, p: [f64; 3]| body(i).face_within(p.into(), TOUCH).ok().flatten().is_some();
    let n = on[flat].2;
    // along the corner: the axis, square to the face's normal; across the face, square to both
    let along = vunit(vsub(axis, vscale(n, dot(axis, n))))?;
    let across = cross(n, along);
    // the section: x across the face, y off it, its origin on the face under the axis
    let height = dot(vsub(o, pair[flat]), n);
    let origin = vsub(o, vscale(n, height));
    if radius <= 1e-6 || height.abs() > radius + TOUCH {
        return None;
    }
    // half the width the face cuts the cylinder to (none where the cylinder only touches it)
    let half_width = (radius * radius - height * height).max(0.0).sqrt();
    // a bar's outside, or the inside of a tube
    let v = vsub(pair[round], o);
    let out = if dot(on[round].2, vsub(v, vscale(along, dot(v, along)))) >= 0.0 { 1.0 } else { -1.0 };
    // the side of the axis the joint was picked on: by the flat face's point, else the round one's
    let side_of = |p: [f64; 3]| dot(vsub(p, origin), across);
    let side = if side_of(pair[flat]).abs() > 1e-6 { side_of(pair[flat]).signum() } else { side_of(pair[round]).signum() };
    // the root, where the face meets the cylinder on that side, and its angle round the axis
    let root_x = side * half_width;
    let root_angle = (-height).atan2(root_x);
    // the cosine of half the angle the two legs leave the root at
    let half = ((1.0 + out * height / radius) / 2.0).max(0.0).sqrt();
    let dip = match face {
        FilletFace::Concave { depth } => depth,
        _ => 0.0,
    };
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(_) if half < 1e-6 => return None,
        FilletSize::Throat(a) => [(a + dip) / half; 2],
    };
    let (on_flat, on_round) = (legs[flat], legs[round]);
    // the leg on the cylinder runs along its arc, less than a quarter turn; inside a tube the
    // flat leg stays inside it
    let turn = on_round / radius;
    if turn >= std::f64::consts::FRAC_PI_2 || (out < 0.0 && on_flat >= 2.0 * half_width) {
        return None;
    }
    let on_circle = |angle: f64| Vec2::new(radius * angle.cos(), height + radius * angle.sin());
    let toe_flat = Vec2::new(root_x + out * side * on_flat, 0.0);
    let toe_angle = root_angle + side * turn;
    let toe_round = on_circle(toe_angle);
    // round a bar the face from toe to toe clears the bar
    if out > 0.0 && (toe_flat.x - toe_round.x) * toe_round.x + (toe_flat.y - toe_round.y) * (toe_round.y - height) < 0.0 {
        return None;
    }
    // where the legs start: at the root, or (a cylinder that only touches the face meets it at
    // no angle) where the two are ROOT_GAP apart
    let (start_flat, start_angle) = if out * height / radius > 0.95 {
        if out < 0.0 {
            return None;
        }
        let low = ROOT_GAP - height;
        let gap_x = (radius * radius - low * low).max(0.0).sqrt();
        (Vec2::new(side * gap_x, 0.0), low.atan2(side * gap_x))
    } else {
        (Vec2::new(root_x, 0.0), root_angle)
    };
    // each leg reaches past where the section starts
    if (toe_flat.x - start_flat.x) * out * side <= 0.05 || (toe_angle - start_angle) * side * radius <= 0.05 {
        return None;
    }
    // how far along the corner both faces reach
    let reach = |i: usize| -> Option<(f64, f64)> {
        let face = on[i].1 as u32;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (faces, points) in body(i).edge_faces_and_points() {
            if !faces.contains(&face) {
                continue;
            }
            for p in points {
                let t = dot(vsub([p.x, p.y, p.z], origin), along);
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
        (hi > lo).then_some((lo, hi))
    };
    let (first, second) = (reach(0)?, reach(1)?);
    let (from, to) = (first.0.max(second.0), first.1.min(second.1));
    if to - from <= 0.1 {
        return None;
    }
    // the faces meet, and each leg lies on its part, at both ends and in the middle
    let place = |p: Vec2, t: f64| vadd(vadd(origin, vscale(along, t)), vadd(vscale(across, p.x), vscale(n, p.y)));
    for t in [from + 0.05, (from + to) / 2.0, to - 0.05] {
        let meets = touches(flat, place(Vec2::new(root_x + out * side * 0.02, 0.0), t))
            && touches(round, place(on_circle(root_angle + side * 0.02 / radius), t));
        let legs_lie = touches(flat, place(Vec2::new(root_x + out * side * on_flat * 0.98, 0.0), t))
            && touches(round, place(on_circle(root_angle + side * turn * 0.98), t));
        if !meets || !legs_lie {
            return None;
        }
    }
    let wall_flat = vec![Seg2::Line { a: toe_flat, b: start_flat }];
    let wall_round = vec![Seg2::Arc { center: Vec2::new(0.0, height), radius, start: toe_angle, sweep: start_angle - toe_angle }];
    let region = faced_section(start_flat, [toe_flat, toe_round], [wall_flat, wall_round], face)?;
    let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(across), y: Vec3::from(n) };
    extrude_planar_regions(&frame, &[region], from, to).ok()
}

/// How thick the thinner of the two parts of a fillet's first joint is there (mm, to 0.01): each
/// part measured by rays through it, in from its face of the joint and, from just under that
/// face, along the other face's normal both ways (a sheet picked on its end face is as thick as
/// that face is high). `None` where it cannot be read.
fn thinner_sheet(picks: &[FilletPick], parts: &[(&str, &Body)]) -> Option<f64> {
    const OFF: f64 = 0.05;
    let pair = match *picks.first()? {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => corner_as_faces(q, parts)?,
    };
    let on = [face_at(parts, pair[0])?, face_at(parts, pair[1])?];
    // how far along `way` from `from` the body's first face is
    let first = |body: &Body, from: [f64; 3], way: [f64; 3]| -> Option<f64> {
        body.face_hits_by_ray(from, way).ok()?.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).min_by(f64::total_cmp)
    };
    let mut thinnest: Option<f64> = None;
    for i in [0, 1] {
        let (part, _, n) = on[i];
        let (body, across) = (parts[part].1, on[1 - i].2);
        // (along the part's own face, where the other one does not stand square on it: a
        // sheet's end on a curved sheet)
        let across = vunit(vsub(across, vscale(n, dot(across, n)))).unwrap_or(across);
        let inside = vsub(pair[i], vscale(n, OFF));
        // in from the face: from just under it to the face behind
        let through = first(body, inside, vscale(n, -1.0)).map(|d| d + OFF);
        let high = first(body, inside, across).zip(first(body, inside, vscale(across, -1.0))).map(|(up, down)| up + down);
        for t in [through, high].into_iter().flatten() {
            thinnest = Some(thinnest.map_or(t, |least| least.min(t)));
        }
    }
    thinnest.map(|t| (t * 100.0).round() / 100.0).filter(|t| *t > 0.0)
}

/// The metal a deep penetration fillet fuses past its corner, one body for each joint: under the
/// legs from near each toe down to the point `deep` (the throat with penetration, s) from the
/// weld's face, measured along the throat. It lies inside the parts, next to the bead, so it
/// shows in a section and through see-through parts. Straight corners of two flat faces only;
/// `shortened`: the bead's ends are tapered or rounded, so the root stops a leg short of them.
fn fused_roots(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    beads: &[Body],
    size: FilletSize,
    deep: f64,
    shortened: bool,
) -> std::result::Result<Vec<Body>, WeldNotice> {
    let _span = solidcraft_profile::span("weld", "fused_roots");
    const NOT_DRAWN: WeldNotice = WeldNotice::PenetrationNotDrawn;
    let edges: Vec<(Vec<u32>, Vec<Vec3>)> = beads.iter().flat_map(Body::edge_faces_and_points).collect();
    let mut roots = Vec::new();
    for pick in picks {
        let pair = match *pick {
            FilletPick::Faces(pair) => pair,
            FilletPick::Edge(q) => corner_as_faces(q, parts).ok_or(NOT_DRAWN)?,
        };
        let (Some((pa, fa, na)), Some((pb, fb, nb))) = (face_at(parts, pair[0]), face_at(parts, pair[1])) else {
            return Err(NOT_DRAWN);
        };
        if parts[pa].1.planar_face(fa).is_none() || parts[pb].1.planar_face(fb).is_none() {
            return Err(NOT_DRAWN);
        }
        // along the corner, and up each face from it (towards the air in front of the other face)
        let (Some(along), Some(ta), Some(tb)) =
            (vunit(cross(na, nb)), vunit(vsub(nb, vscale(na, dot(na, nb)))), vunit(vsub(na, vscale(nb, dot(na, nb)))))
        else {
            return Err(NOT_DRAWN);
        };
        let slope = dot(ta, nb);
        if slope < 1e-6 {
            return Err(NOT_DRAWN);
        }
        // the corner: on the first face, where the second face's plane crosses it
        let root = vadd(pair[0], vscale(ta, dot(vsub(pair[1], pair[0]), nb) / slope));
        let half = ((1.0 + dot(ta, tb)) / 2.0).max(0.0).sqrt();
        let [z1, z2] = match size {
            FilletSize::Legs(legs) => legs,
            FilletSize::Throat(_) if half < 1e-6 => return Err(NOT_DRAWN),
            FilletSize::Throat(a) => [a / half; 2],
        };
        // the section: x up the first face, the corner at its origin
        let y = cross(along, ta);
        let toes = [Vec2::new(z1, 0.0), Vec2::new(z2 * dot(tb, ta), z2 * dot(tb, y))];
        let (dx, dy) = (toes[1].x - toes[0].x, toes[1].y - toes[0].y);
        let chord = dx.hypot(dy);
        if chord < 1e-6 {
            return Err(NOT_DRAWN);
        }
        let throat = (toes[0].x * toes[1].y - toes[0].y * toes[1].x).abs() / chord;
        let depth = deep - throat;
        if depth <= 1e-6 || throat < 1e-6 {
            return Err(WeldNotice::PenetrationTooSmall { throat });
        }
        // the throat runs from the corner square to the line from toe to toe
        let share = -(toes[0].x * dx + toes[0].y * dy) / (chord * chord);
        let foot = Vec2::new(toes[0].x + dx * share, toes[0].y + dy * share);
        let apex = Vec2::new(-foot.x / throat * depth, -foot.y / throat * depth);
        // from just inside each toe: the root stays under the bead's own legs
        const UNDER: f64 = 0.85;
        let mut corners =
            [apex, Vec2::new(toes[0].x * UNDER, toes[0].y * UNDER), Vec2::new(0.0, 0.0), Vec2::new(toes[1].x * UNDER, toes[1].y * UNDER)];
        // counter-clockwise
        let area: f64 = (0..4).map(|i| corners[i].x * corners[(i + 1) % 4].y - corners[(i + 1) % 4].x * corners[i].y).sum();
        if area < 0.0 {
            corners.reverse();
        }
        // as long as the bead is there: its own edges' points near this corner, along it
        let reach = 1.5 * z1.max(z2) + 0.1;
        let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
        for point in edges.iter().flat_map(|(_, points)| points) {
            let v = vsub([point.x, point.y, point.z], root);
            let t = dot(v, along);
            if dot(vsub(v, vscale(along, t)), vsub(v, vscale(along, t))).sqrt() <= reach {
                from = from.min(t);
                to = to.max(t);
            }
        }
        if shortened {
            from += z1.max(z2);
            to -= z1.max(z2);
        }
        // a bead too short for a root between its shaped ends
        if to - from <= 0.1 {
            continue;
        }
        let frame = Plane { origin: Vec3::from(root), x: Vec3::from(ta), y: Vec3::from(y) };
        let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
        roots.push(extrude_planar_regions(&frame, &[region], from, to).map_err(|_| NOT_DRAWN)?);
    }
    Ok(roots)
}

/// How far off a joint's line the points naming its two faces are put (mm).
const OFF_JOINT: f64 = 0.5;

/// How far off its face a clicked point may lie and still be put on it (mm).
const PICK_SNAP: f64 = 1.0;

/// The face of another part that makes a joint with face `face` of part `part` near `at` (a point
/// on that face): the nearest face of a part within [`NEIGHBOUR_REACH`] that does not lie flat
/// against it. Gives how far it is, a point on it just off the joint, and its normal there.
fn joint_face(part: usize, face: usize, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<(f64, [f64; 3], [f64; 3])> {
    let n = parts[part].1.face_normal_at(face, at.into()).ok().flatten()?;
    let n = [n.x, n.y, n.z];
    let mut best: Option<(f64, [f64; 3], [f64; 3])> = None;
    for other in (0..parts.len()).filter(|&o| o != part).map(|o| parts[o].1) {
        if distance(other, at) > NEIGHBOUR_REACH {
            continue;
        }
        for f in 0..other.face_count() {
            let Some(v) = other.point_lies_on_face(f, at.into(), NEIGHBOUR_REACH).ok().flatten() else { continue };
            let v = [v.x, v.y, v.z];
            let Some(m) = other.face_normal_at(f, v.into()).ok().flatten() else { continue };
            let m = [m.x, m.y, m.z];
            // lying flat against the picked face: the two touch, they make no corner
            if dot(n, m).abs() > 0.9 {
                continue;
            }
            let d = to_segment(at, [v, v]);
            if best.is_none_or(|(b, _, _)| d < b) {
                let off = [v[0] + n[0] * OFF_JOINT, v[1] + n[1] * OFF_JOINT, v[2] + n[2] * OFF_JOINT];
                let off = other.point_lies_on_face(f, off.into(), 2.0 * OFF_JOINT).ok().flatten().map_or(off, |w| [w.x, w.y, w.z]);
                best = Some((d, off, m));
            }
        }
    }
    best
}

/// One face picked for a fillet (`at` on it): the pair of points naming the joint it makes with
/// the part beside it, its own face first.
fn face_as_faces(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    joint_face(p.part, p.index, at, parts).map(|(_, other, _)| [at, other])
}

/// An edge picked where two separate parts meet (a tube's foot on a plate): the pair of points
/// naming the joint, on the face of the edge's part that stands off the other part and on the
/// other part's face under it.
fn edge_as_faces(p: &Picked, parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let q = p.at?;
    let body = parts[p.part].1;
    let adjacency = body.edge_faces_and_points();
    let (faces, _) = adjacency.get(p.index)?;
    let (_, wall, other, m) = faces
        .iter()
        .filter_map(|&f| joint_face(p.part, f as usize, q, parts).map(|(d, other, m)| (d, f as usize, other, m)))
        .min_by(|x, y| x.0.total_cmp(&y.0))?;
    // on the wall, off the edge, up along the other part's normal
    let up = [q[0] + m[0] * OFF_JOINT, q[1] + m[1] * OFF_JOINT, q[2] + m[2] * OFF_JOINT];
    let on_wall = body.point_lies_on_face(wall, up.into(), 2.0 * OFF_JOINT).ok().flatten().map_or(up, |w| [w.x, w.y, w.z]);
    Some([on_wall, other])
}

/// The joint of `kind` found between two parts that the picks name best: the most picked faces
/// among its own, then nearest the first point picked. `first` is the part found as part 0.
fn nearest<'j>(joints: &'j [FoundJoint], kind: Option<JointKind>, picks: &[Picked], first: usize) -> Option<&'j FoundJoint> {
    let point = picks.iter().find_map(|p| p.at);
    let score = |j: &FoundJoint| {
        let hits = picks.iter().filter(|p| !p.edge && j.faces.iter().any(|f| (f.part == 0) == (p.part == first) && f.face == p.index)).count();
        let far = point.map_or(0.0, |q| to_segment(q, j.path));
        (hits, -far)
    };
    joints.iter().filter(|j| kind.is_none_or(|k| j.kind == k)).max_by(|a, b| {
        let (ha, fa) = score(a);
        let (hb, fb) = score(b);
        ha.cmp(&hb).then(fa.total_cmp(&fb))
    })
}

fn to_segment(q: [f64; 3], [a, b]: [[f64; 3]; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [q[0] - a[0], q[1] - a[1], q[2] - a[2]];
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let t = if dd > 0.0 { ((w[0] * d[0] + w[1] * d[1] + w[2] * d[2]) / dd).clamp(0.0, 1.0) } else { 0.0 };
    let r = [w[0] - t * d[0], w[1] - t * d[1], w[2] - t * d[2]];
    (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt()
}

/// A root bead's height below the plates for a melt-through root (mm); a backing run is twice it.
const ROOT_BEAD: f64 = 1.0;

fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    // both sides: one bead through the whole groove with a face on each side where the groove
    // is read from the two plates and filled whole (an X or a K groove is then one section, so
    // the bead's end is one face; a V with a run on its root side), else one bead from each face
    if s.both_sides {
        if s.penetration != "partial"
            && let Ok(built) = butt_from(s, parts, false, true)
        {
            return Ok(built);
        }
        let mut built = butt_from(s, parts, false, false)?;
        let other = butt_from(s, parts, true, false)?;
        // the second bead ends where the first one is: one plate's square face (a K groove) is
        // welded from both sides, and the two beads would run through each other
        let mut far = Vec::new();
        for body in other.bodies {
            let mut left = Some(body);
            for near in &built.bodies {
                let Some(whole) = left.take() else { break };
                left = match solidcraft_kernel::boolean(&whole, near, BoolOp::Cut) {
                    Ok(cut) => cut,
                    Err(_) => Some(whole),
                };
            }
            far.extend(left);
        }
        built.bodies.extend(far);
        built.notices.extend(other.notices);
        return Ok(built);
    }
    // the other side: welded from the opposite face. A groove closed there says so, rather than
    // drawing the arrow side's bead again
    butt_from(s, parts, s.side == "other", false)
}

/// The refusal of a weld made on the stretch of a joint (T241) whose parts no longer meet there.
const STRETCH_GONE: WeldBuildRefusal = WeldBuildRefusal::Picks("the two parts no longer meet along the stretch of the joint this weld was made on");

/// A butt weld `built` on the stretch of its joint left where another part stands on it (T241:
/// weld all found joints): its bodies cut square to the joint at the stretch's ends, not through
/// the other part. `built` itself for a weld on its whole joint.
// shortcut: the groove is built whole and cut, so a stretch's ends are square; upgrade when the
// groove builder takes a stretch (`groove_weld_over` counts mm from its own joint's start)
fn butt_to_stretch(s: &WeldSettings, parts: &[(&str, &Body)], built: BuiltWeld) -> Result<BuiltWeld> {
    use solidcraft_geom::PlaneGeom as _;
    if s.stretch.is_none() {
        return Ok(built);
    }
    let groove = picked(s, "groove", parts)?;
    let [a, b] = named(&[&groove])[..] else {
        return Err(STRETCH_GONE);
    };
    let joint = crate::weld_joints::joint_of(s, [parts[a].1, parts[b].1], DEFAULT_REACH_MM)?.ok_or(STRETCH_GONE)?;
    let [p, q] = joint.path;
    let d = vsub(q, p);
    // each end's plane facing the other end: the side kept
    let (Some(start), Some(end)) = (Plane::from_normal(Vec3::from(p), Vec3::from(d)), Plane::from_normal(Vec3::from(q), Vec3::from(vscale(d, -1.0)))) else {
        return Err(STRETCH_GONE);
    };
    let mut bodies = Vec::new();
    for body in &built.bodies {
        if let Some(kept) = solidcraft_kernel::half_space(body, &start, true)?.0 {
            bodies.extend(solidcraft_kernel::half_space(&kept, &end, true)?.0);
        }
    }
    if bodies.is_empty() {
        return Err(STRETCH_GONE);
    }
    Ok(BuiltWeld { bodies, notices: built.notices })
}

/// A butt weld's bead from the arrow side, or from the other side (`other_side`). With `through`
/// (a weld on both sides) it is one bead from the arrow side through every groove face of each
/// plate, closed on the other side by a second face like the first: only where the groove is
/// read from the two plates, refused otherwise.
fn butt_from(s: &WeldSettings, parts: &[(&str, &Body)], other_side: bool, through: bool) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "butt_from");
    let mut groove = picked(s, "groove", parts)?;
    let area = picked(s, "area", parts)?;
    // one plate picked (its bevel, say): the other is the part nearest across the gap, its face
    // nearest the pick as its pick
    if let [a] = named(&[&groove])[..]
        && let Some(q) = groove.iter().find_map(|p| p.at)
    {
        let near: Vec<(usize, f64, usize)> = (0..parts.len())
            .filter(|&i| i != a)
            .filter_map(|i| parts[i].1.nearest_face(q.into()).map(|(d, f)| (i, d, f)))
            .filter(|&(_, d, _)| d <= GROOVE_REACH)
            .collect();
        // the plate the picked face looks at before a nearer part beside the joint (a backing
        // strip under the root)
        let looked = looked_from(&groove, parts);
        let facing: Vec<(usize, f64, usize)> = near.iter().copied().filter(|&(i, ..)| looked.is_some_and(|(v, n)| looks_at(parts[i].1, v, n))).collect();
        let across = if facing.is_empty() { &near } else { &facing }.iter().copied().min_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((part, _, index)) = across {
            groove.push(Picked { part, index, at: None, edge: false });
        }
    }
    let mut backing = picked(s, "backing", parts)?;
    // a weld on a backing strip with no strip named: the second part picked is the strip where
    // the first plate's face does not look at it but at a third part (the strip was clicked
    // before the other plate); else a third part lying against both plates
    if crate::weld::BACKING_ROOTS.contains(&s.root.as_str())
        && backing.is_empty()
        && let [a, b] = named(&[&groove])[..]
    {
        let looked = looked_from(&groove, parts);
        let plate = looked.filter(|&(v, n)| !looks_at(parts[b].1, v, n)).and_then(|(v, n)| {
            (0..parts.len())
                .filter(|&d| d != a && d != b && looks_at(parts[d].1, v, n))
                .filter_map(|d| parts[d].1.nearest_face(v.into()).map(|(dist, f)| (d, dist, f)))
                .filter(|&(_, dist, _)| dist <= GROOVE_REACH)
                .min_by(|x, y| x.1.total_cmp(&y.1))
        });
        if let Some((part, _, index)) = plate {
            let strip = groove.iter().find(|p| p.part == b && !p.edge).map(|p| p.index).unwrap_or(0);
            groove.retain(|p| p.part != b);
            groove.push(Picked { part, index, at: None, edge: false });
            backing.push(Picked { part: b, index: strip, at: None, edge: false });
        } else if let Some(c) = (0..parts.len()).find(|&c| c != a && c != b && lies_against(parts[c].1, parts[a].1) && lies_against(parts[c].1, parts[b].1)) {
            backing.push(Picked { part: c, index: 0, at: None, edge: false });
        }
    }
    let order = named(&[&groove]);
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs faces or edges of two plates in `groove`"));
    };
    let outer = |part: usize| area.iter().filter(|p| p.part == part).map(|p| p.index).collect::<Vec<_>>();
    // a groove of several faces a plate (a V with a root face, Y, U, J, X, K): every groove face
    // and each plate's outer face are read from the two plates, whatever was picked
    let read = if area.is_empty() { groove_sides(parts[a].1, parts[b].1, groove.iter().find_map(|p| p.at)) } else { None };
    let side = usize::from(other_side);
    // through the whole groove: each plate's arrow side, then the faces only its other side has
    let whole = |sides: &[Option<GrooveSide>; 2]| -> Option<(Vec<usize>, Vec<usize>)> {
        let (outer, arrow) = sides[0].as_ref()?;
        let rest = sides[1].iter().flat_map(|(_, faces)| faces).filter(|f| !arrow.contains(f));
        Some((vec![*outer], arrow.iter().chain(rest).copied().collect()))
    };
    let ((oa, fa), (ob, fb)) = match read.as_ref().map(|r| (&r[0][side], &r[1][side])) {
        _ if through => match read.as_ref().map(|r| (whole(&r[0]), whole(&r[1]))) {
            Some((Some(left), Some(right))) => (left, right),
            _ => return Err(WeldBuildRefusal::Picks("this groove is not read through from side to side")),
        },
        Some((Some((oa, fa)), Some((ob, fb)))) => ((vec![*oa], fa.clone()), (vec![*ob], fb.clone())),
        Some(_) if other_side => return Err(WeldBuildRefusal::Picks("this groove is not open on the other side")),
        _ => (plate(parts[a].1, &groove, a, outer(a), parts[b].1, other_side)?, plate(parts[b].1, &groove, b, outer(b), parts[a].1, other_side)?),
    };
    // (an added fillet is in the symbol only: the groove's bead builds without it)
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    // the root side of a full-penetration weld: flat as welded, a root bead for melt-through,
    // a larger one for a backing run
    let root_bead = match (depth, s.root.as_str()) {
        // welded from both sides: the root lies inside the weld, with no bead of its own
        _ if s.both_sides => None,
        (None, "melt_through") => Some(ROOT_BEAD),
        (None, "backing_run") => Some(2.0 * ROOT_BEAD),
        _ => None,
    };
    // blended toes: a convex face running out over the plates by the overlap (T142)
    let face = if s.blend_toes {
        Contour::ConvexBlended { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) }
    } else {
        contour(s)
    };
    let passes_not_shown = || if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
    let groove_notes = |notes: Vec<WeldNote>| -> Vec<WeldNotice> { notes.into_iter().map(WeldNotice::Groove).chain(passes_not_shown()).collect() };
    // a joint with no groove (square ends touching): its flat mark on each side it has
    let unmarked = |ng: Box<NoGroove>| -> Result<BuiltWeld> {
        let mut bodies = vec![ng.mark(&ng.arrow, ng.arrow.mark_width(), MARK_HEIGHT)?];
        if let Some(other) = &ng.other {
            bodies.push(ng.mark(other, other.mark_width(), MARK_HEIGHT)?);
        }
        Ok(BuiltWeld { bodies, notices: groove_notes(ng.notes) })
    };
    let build = |second_face: Option<Contour>| -> Result<BuiltWeld> {
        let sides = [(oa.as_slice(), fa.as_slice()), (ob.as_slice(), fb.as_slice())];
        butt_bead(s, parts, [a, b], sides, &backing, &FillOptions { face, second_face, depth }, &groove_notes, &unmarked)
    };
    if through {
        return build(Some(face));
    }
    let Some(height) = root_bead else { return build(None) };
    let full = build(Some(Contour::Convex { height }));
    let Err(refused) = full else { return full };
    // the groove builds without a root bead: the one asked for is too high for the root opening,
    // so the highest of a few lower ones that builds, else none, and the user is told
    let Ok(mut plain) = build(None) else { return Err(refused) };
    for k in [0.6, 0.35, 0.2] {
        if let Ok(mut built) = build(Some(Contour::Convex { height: height * k })) {
            built.notices.push(WeldNotice::RootBead { height: Some(height * k) });
            return Ok(built);
        }
    }
    plain.notices.push(WeldNotice::RootBead { height: None });
    Ok(plain)
}

/// The bead of a butt weld whose plates are read: `sides` is each plate's arrow-side faces and
/// its groove faces, `options` the bead's faces and depth.
fn butt_bead(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    [a, b]: [usize; 2],
    [(oa, fa), (ob, fb)]: [(&[usize], &[usize]); 2],
    backing: &[Picked],
    options: &FillOptions,
    groove_notes: &dyn Fn(Vec<WeldNote>) -> Vec<WeldNotice>,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "butt_bead");
    if oa.len() > 1 || ob.len() > 1 {
        if !backing.is_empty() {
            return Err(WeldBuildRefusal::NotBuiltYet("a bent groove on a backing strip"));
        }
        let picks = [&BentPick { part: parts[a].1, faces: fa, outer: oa }, &BentPick { part: parts[b].1, faces: fb, outer: ob }];
        let g = bent_groove_weld(picks, options)?;
        let notices = groove_notes(g.notes());
        return Ok(BuiltWeld { bodies: vec![g.body], notices });
    }
    let [Some(&oa0), Some(&ob0)] = [oa.first(), ob.first()] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs each plate's face on the arrow side"));
    };
    let (left, right) = (GroovePick { part: parts[a].1, faces: fa, outer: oa0 }, GroovePick { part: parts[b].1, faces: fb, outer: ob0 });
    let mut touching = vec![parts[a].1, parts[b].1];
    let g = match backing.first() {
        Some(strip) => {
            touching.push(parts[strip.part].1);
            let body = parts[strip.part].1;
            // the strip's face under the root: the one clicked, else its first flat face the root lies on
            let faces = std::iter::once(strip.index).chain((0..body.face_count()).filter(|&f| f != strip.index && body.planar_face(f).is_some()));
            let mut found = None;
            let mut refused = None;
            for face in faces {
                match groove_weld_on_backing([&left, &right], options, Backing { part: body, face }) {
                    Ok(g) => {
                        found = Some(g);
                        break;
                    }
                    Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
                    Err(e @ GrooveRefusal::BackingNotUnderRoot { .. }) => refused = refused.or(Some(e)),
                    Err(e) => return Err(e.into()),
                }
            }
            match (found, refused) {
                (Some(g), _) => g,
                (None, Some(e)) => return Err(e.into()),
                (None, None) => return Err(WeldBuildRefusal::Picks("the backing strip has no flat face")),
            }
        }
        None => match groove_weld([&left, &right], options) {
            Ok(g) => g,
            Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
            // round tubes end to end: the groove turned about their axis
            Err(e @ (GrooveRefusal::OuterFaceNotPlane { .. } | GrooveRefusal::GrooveFaceNotStraight { .. })) => {
                let Ok(r) = revolved_groove_weld([&left, &right], options) else {
                    return Err(e.into());
                };
                let notices = groove_notes(r.notes());
                return Ok(BuiltWeld { bodies: vec![r.body], notices });
            }
            Err(e) => return Err(e.into()),
        },
    };
    let notices = g.notes().into_iter().map(WeldNotice::Groove).collect();
    // no layout saved, or one pass: the bead itself (one pass drawn as a single round bar through
    // the whole section's corners bulges far out of the groove)
    if wants_passes(s) && s.passes.iter().sum::<u32>() > 1 {
        let layout: &[u32] = &s.passes;
        // each pass kept to the bead itself: no bulge under the root, over the plates or past the ends
        let mut bodies = Vec::new();
        for pass in weld_passes(&g.body, &g.frame, &touching, layout)? {
            if let Some(kept) = solidcraft_kernel::boolean(&pass.body, &g.body, BoolOp::Intersect)? {
                bodies.push(kept);
            }
        }
        if bodies.is_empty() {
            bodies.push(g.body);
        }
        return Ok(BuiltWeld { bodies, notices });
    }
    Ok(BuiltWeld { bodies: vec![g.body], notices })
}

/// One plate of a groove, part `part`, from its picks in `groove` (faces or edges, any order) and
/// its arrow-side faces picked in `area` (`outer`): its arrow-side faces and its groove faces.
/// With no `area` pick the face farthest from the `other` plate is the arrow side; a plate with
/// only its top face picked has its groove face found across its edge nearest the other plate
/// (picking rules, 30 Nov).
fn plate(body: &Body, groove: &[Picked], part: usize, outer: Vec<usize>, other: &Body, other_side: bool) -> Result<(Vec<usize>, Vec<usize>)> {
    let _span = solidcraft_profile::span("weld", "plate");
    let adjacency = body.edge_faces_and_points();
    let mut faces: Vec<usize> = Vec::new();
    for p in groove.iter().filter(|p| p.part == part) {
        let found: Vec<usize> =
            if p.edge { adjacency.get(p.index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default() } else { vec![p.index] };
        faces.extend(found.into_iter().filter(|f| !outer.contains(f)));
    }
    let mut seen = Vec::new();
    faces.retain(|f| {
        if seen.contains(f) {
            false
        } else {
            seen.push(*f);
            true
        }
    });
    if !outer.is_empty() {
        return Ok((outer, faces));
    }
    let edges_of = |f: usize| adjacency.iter().filter(move |(fs, _)| fs.iter().any(|&g| g as usize == f));
    let far = |f: usize| mean_distance(other, edges_of(f).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])));
    let neighbours = |f: usize| {
        let mut out: Vec<usize> = Vec::new();
        for g in edges_of(f).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)) {
            if g != f && !out.contains(&g) {
                out.push(g);
            }
        }
        out
    };
    // whether face `f` faces the other plate (a face in the gap, a bevel) rather than lying beside
    // it (the top): a millimetre's step along its normal changes the distance to the other plate
    // (flat or curved: a tube's bevel is a cone, a U groove's wall a cylinder)
    let faces_other = |f: usize| {
        let pts: Vec<[f64; 3]> = edges_of(f).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])).collect();
        if pts.is_empty() {
            return false;
        }
        let k = pts.len() as f64;
        let o = pts.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
        let Some((v, n)) = on_face(body, f, o, GROOVE_REACH) else { return false };
        let step = |t: f64| distance(other, [v[0] + n[0] * t, v[1] + n[1] * t, v[2] + n[2] * t]);
        (step(1.0) - step(-1.0)).abs() > 0.5
    };
    // the mean distance from the other plate of the edge faces `f` and `g` share
    let shared_far = |f: usize, g: usize| {
        let shared = adjacency.iter().filter(|(fs, _)| fs.iter().any(|&x| x as usize == f) && fs.iter().any(|&x| x as usize == g));
        mean_distance(other, shared.flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])))
    };
    let (outer, groove) = match faces[..] {
        [] => return Err(WeldBuildRefusal::Picks("a butt weld needs a face or an edge picked on each plate")),
        // a bevel or a face in the gap: the arrow side is where the groove opens, across its edge
        // farthest from the other plate; a square face (both edges as far) takes its largest neighbour
        [f] if faces_other(f) => {
            let ns = neighbours(f);
            let fars: Vec<f64> = ns.iter().map(|&g| shared_far(f, g)).filter(|d| d.is_finite()).collect();
            let spread = fars.iter().copied().fold(f64::NEG_INFINITY, f64::max) - fars.iter().copied().fold(f64::INFINITY, f64::min);
            let area = |g: usize| body.face_area(g).ok().flatten().unwrap_or(0.0);
            let outer = if spread > 0.1 {
                let sides = ns.iter().copied().filter(|&g| shared_far(f, g).is_finite());
                // (the other side: across the edge nearest the other plate, the groove's root)
                if other_side {
                    sides.min_by(|x, y| shared_far(f, *x).total_cmp(&shared_far(f, *y)))
                } else {
                    sides.max_by(|x, y| shared_far(f, *x).total_cmp(&shared_far(f, *y)))
                }
            } else {
                // a square gap: the plate's two sides are its largest neighbours; the arrow side
                // is the upper one (Z up), the other side the lower one
                let largest = ns.iter().map(|&g| area(g)).fold(0.0, f64::max);
                let middle = |g: usize| {
                    let (sum, n) = edges_of(g)
                        .flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z]))
                        .fold(([0.0; 3], 0usize), |(s, n), p| ([s[0] + p[0], s[1] + p[1], s[2] + p[2]], n + 1));
                    if n == 0 { [0.0; 3] } else { sum.map(|c| c / n as f64) }
                };
                let large: Vec<usize> = ns.iter().copied().filter(|&g| area(g) >= 0.99 * largest).collect();
                // plates standing upright have no upper side: the first axis of Z, X, Y their two
                // sides differ along, the same one for both plates
                let axis = [2, 0, 1]
                    .into_iter()
                    .find(|&c| {
                        let levels = large.iter().map(|&g| middle(g)[c]);
                        levels.clone().fold(f64::NEG_INFINITY, f64::max) - levels.fold(f64::INFINITY, f64::min) > 0.1
                    })
                    .unwrap_or(2);
                let height = |g: usize| middle(g)[axis];
                let sides = large.iter().copied();
                if other_side { sides.min_by(|x, y| height(*x).total_cmp(&height(*y))) } else { sides.max_by(|x, y| height(*x).total_cmp(&height(*y))) }
            };
            (outer.ok_or(WeldBuildRefusal::Picks("the face picked in the gap has no neighbour"))?, vec![f])
        }
        // the top face: its groove face is across its edge nearest the other plate
        [f] if neighbours(f).into_iter().any(|g| far(g) < far(f)) => {
            let nearest = edges_of(f).filter(|(_, pts)| !pts.is_empty()).min_by(|x, y| {
                let (a, b) = (x.1.iter().map(|v| [v.x, v.y, v.z]), y.1.iter().map(|v| [v.x, v.y, v.z]));
                mean_distance(other, a).total_cmp(&mean_distance(other, b))
            });
            (f, nearest.map(|(fs, _)| fs.iter().map(|&g| g as usize).filter(|&g| g != f).collect()).unwrap_or_default())
        }
        // the face across the gap: the arrow side is its largest neighbour
        [f] => {
            let area = |g: usize| body.face_area(g).ok().flatten().unwrap_or(0.0);
            let outer = neighbours(f).into_iter().max_by(|x, y| area(*x).total_cmp(&area(*y)));
            (outer.ok_or(WeldBuildRefusal::Picks("the face picked in the gap has no neighbour"))?, vec![f])
        }
        [first, ..] => {
            let outer = faces.iter().copied().max_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap_or(first);
            (outer, faces.iter().copied().filter(|&g| g != outer).collect())
        }
    };
    if groove.is_empty() {
        return Err(WeldBuildRefusal::Picks("no groove face found on a plate: pick its face in the gap too"));
    }
    Ok((vec![outer], groove))
}

/// The first face picked with its point, as the point on that face and the face's normal there.
fn looked_from(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<([f64; 3], [f64; 3])> {
    let p = picks.iter().find(|p| !p.edge && p.at.is_some())?;
    on_face(parts.get(p.part)?.1, p.index, p.at?, 0.1)
}

/// Whether a face with normal `n` at its point `v` looks at `body` across a gap: the way to the
/// body's nearest point runs out of the face.
fn looks_at(body: &Body, v: [f64; 3], n: [f64; 3]) -> bool {
    let Some((d, f)) = body.nearest_face(v.into()) else { return false };
    d > TOUCH && on_face(body, f, v, d + 0.01).and_then(|(w, _)| vunit(vsub(w, v))).is_some_and(|dir| dot(n, dir) > 0.05)
}

/// Whether `body` lies against `other`: one of its corners is on it.
fn lies_against(body: &Body, other: &Body) -> bool {
    body.edge_faces_and_points().iter().flat_map(|(_, pts)| pts.iter()).any(|v| distance(other, [v.x, v.y, v.z]) <= TOUCH)
}

/// How far `p` is from `body`.
fn distance(body: &Body, p: [f64; 3]) -> f64 {
    body.nearest_face(p.into()).map_or(f64::INFINITY, |(d, _)| d)
}

/// The mean distance of `points` from `body`; infinite for none.
fn mean_distance(body: &Body, points: impl Iterator<Item = [f64; 3]>) -> f64 {
    let (sum, n) = points.fold((0.0, 0usize), |(s, n), p| (s + distance(body, p), n + 1));
    if n == 0 { f64::INFINITY } else { sum / n as f64 }
}

/// What a spot's or a seam's process makes of it (ISO 4063).
enum Heat {
    Resistance,
    Projection,
    Fusion(FusionShape),
}

fn heat(s: &WeldSettings) -> Result<Heat> {
    match s.process.as_deref() {
        None => Ok(Heat::Resistance),
        Some(p) if p.starts_with("23") => Ok(Heat::Projection),
        Some(p) if p.starts_with('2') => Ok(Heat::Resistance),
        Some(p) if p.starts_with("51") || p.starts_with("52") => Ok(Heat::Fusion(FusionShape::Tapered)),
        Some(p) if p.starts_with('1') => Ok(Heat::Fusion(FusionShape::Straight)),
        Some(_) => Err(WeldBuildRefusal::NotBuiltYet("a spot or seam weld of this process")),
    }
}

fn spot_look(s: &WeldSettings) -> SpotLook {
    match s.spot_look.as_str() {
        "ball" => SpotLook::Ball,
        "marks_ball" => SpotLook::MarksSmallBall,
        "marks_pin" => SpotLook::MarksThinPin,
        "pin" => SpotLook::MarksPinConcaveEnds,
        "dent" => SpotLook::Dent,
        _ => SpotLook::Marks,
    }
}

/// The sheets a spot or a seam goes through, from its picks in `own` and `area`, and where each
/// part is among them.
fn stack<'a>(own: &[Picked], area: &[Picked], parts: &[(&str, &'a Body)]) -> (Vec<usize>, Vec<&'a Body>) {
    let order = named(&[own, area]);
    let sheets = order.iter().map(|&i| parts[i].1).collect();
    (order, sheets)
}

fn place(order: &[usize], part: usize) -> usize {
    order.iter().position(|&i| i == part).unwrap_or(0)
}

/// The sheets of a spot at `at` on face `face` of `top`, `top` first: the other sheets the weld
/// names, else the parts the spot's line meets within [`STACK_REACH`] going into the stack,
/// nearest first, found by the kernel's exact ray from the place along the face's inward normal
/// (picking rules: one click on the top sheet is enough).
fn spot_stack<'a>(top: usize, face: usize, named_sheets: &[usize], at: [f64; 3], parts: &[(&str, &'a Body)]) -> Result<Vec<&'a Body>> {
    let _span = solidcraft_profile::span("weld", "spot_stack");
    let mut order: Vec<usize> = named_sheets.iter().copied().filter(|&i| i != top).collect();
    if order.is_empty() {
        let out = parts[top].1.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
        let inward = [-out.x, -out.y, -out.z];
        let mut hits: Vec<(f64, usize)> = Vec::new();
        for i in (0..parts.len()).filter(|&i| i != top) {
            let near = parts[i].1.face_hits_by_ray(at, inward)?.into_iter().map(|h| h.distance).min_by(f64::total_cmp);
            if let Some(d) = near
                && d <= STACK_REACH
            {
                hits.push((d, i));
            }
        }
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        order = hits.into_iter().map(|(_, i)| i).collect();
    }
    order.insert(0, top);
    Ok(order.into_iter().map(|i| parts[i].1).collect())
}

fn spot(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "spot");
    let points = picked(s, "point", parts)?;
    let area = picked(s, "area", parts)?;
    if points.iter().any(|p| p.edge) {
        return Err(WeldBuildRefusal::Picks("a spot is picked on a face or at a point, not on an edge"));
    }
    let fixed = fixed(s, "point");
    // the top sheet: the first part picked, else the part the first point lies on
    let top = match (points.first(), fixed.first()) {
        (Some(p), _) => p.part,
        (None, Some(&q)) => (0..parts.len())
            .find(|&i| distance(parts[i].1, q) <= TOUCH)
            .ok_or(WeldBuildRefusal::Picks("the point picked for a spot is on no part"))?,
        (None, None) => return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`")),
    };
    let body = parts[top].1;
    // the places: points picked (vertices, sketch points) replace the clicks on the top sheet
    let places: Vec<(usize, [f64; 3])> = if fixed.is_empty() {
        points.iter().filter(|p| p.part == top).map(|p| Ok((p.index, at(p)?))).collect::<Result<_>>()?
    } else {
        fixed
            .iter()
            .map(|&q| {
                let on = points
                    .iter()
                    .find(|p| p.part == top)
                    .map(|p| p.index)
                    .filter(|&f| body.point_lies_on_face(f, q.into(), TOUCH).ok().flatten().is_some());
                let face = on.or_else(|| body.face_within(q.into(), TOUCH).ok().flatten());
                let face = face.ok_or(WeldBuildRefusal::Picks("a point picked for a spot is not on the top sheet"))?;
                // the point taken onto the face, as the builder checks it there
                let onto = body.point_lies_on_face(face, q.into(), TOUCH).ok().flatten().map_or(q, |v| [v.x, v.y, v.z]);
                Ok((face, onto))
            })
            .collect::<Result<_>>()?
    };
    let named_sheets = named(&[&points, &area]);
    let picked_below = named_sheets.iter().any(|&i| i != top);
    let d = size(s, "d")?;
    // the spot's site, on curved faces too for a resistance spot; on sheets
    // found (not picked), the nearest one only when the stack does not take it
    let site = |at: [f64; 3], face: usize, curved: bool| -> Result<(crate::weld_spot::SpotSite, Vec<&Body>)> {
        let resolve = |sheets: &[&Body]| if curved { spot_site_curved(sheets, 0, face, at, d) } else { spot_site(sheets, 0, face, at, d) };
        let sheets = spot_stack(top, face, &named_sheets, at, parts)?;
        if sheets.len() < 2 {
            return Err(WeldBuildRefusal::Picks("no sheet found under the spot: pick a face of the sheet below too"));
        }
        match resolve(&sheets[..]) {
            Ok(site) => Ok((site, sheets)),
            Err(_) if !picked_below && sheets.len() > 2 => {
                let two = sheets[..2].to_vec();
                Ok((resolve(&two[..])?, two))
            }
            Err(e) => Err(e.into()),
        }
    };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    // where no weld through a stack can be built (one sheet alone, a curved sheet the stack does
    // not take), the spot is its mark on the sheet: a disc of its diameter
    let mark_only = |face: usize, at: [f64; 3]| {
        body.planar_face(face).is_none() || spot_stack(top, face, &named_sheets, at, parts).map_or(true, |sheets| sheets.len() < 2)
    };
    match heat(s)? {
        Heat::Resistance => {
            for &(face, at) in &places {
                let (site, sheets) = match site(at, face, true) {
                    Ok(found) => found,
                    Err(_) if mark_only(face, at) => {
                        built.bodies.push(spot_mark(body, face, at, d)?);
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let style = spot_look(s).style().within(d, site.room);
                match spot_weld_on(&sheets, &site, d, style) {
                    Ok(spots) => built.bodies.extend(spots.into_iter().map(|x| x.body)),
                    Err(_) if mark_only(face, at) => built.bodies.push(spot_mark(body, face, at, d)?),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Heat::Fusion(shape) => {
            for &(face, at) in &places {
                let (site, sheets) = match site(at, face, false) {
                    Ok(found) => found,
                    Err(_) if mark_only(face, at) => {
                        built.bodies.push(spot_mark(body, face, at, d)?);
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.at, path: Vec::new(), normal: site.normal, thicknesses, width: d, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                built.bodies.extend(f.pieces.into_iter().map(|x| x.body));
                built.bodies.extend(mark_below(body, face, at, &sheets, d));
                built.notices.extend(f.notices.into_iter().map(WeldNotice::Seam));
            }
        }
        Heat::Projection => {
            let [(face, first), ..] = places[..] else {
                return Err(WeldBuildRefusal::Picks("a projection weld needs its projections picked"));
            };
            if places.iter().any(|(f, _)| *f != face) {
                return Err(WeldBuildRefusal::Picks("a projection weld's projections are picked on one face"));
            }
            let projections = places.iter().map(|&(_, at)| Projection { at, shape: ProjectionShape::Round { d1: d } }).collect::<Vec<_>>();
            let sheets = spot_stack(top, face, &named_sheets, first, parts)?;
            let site = projection_site(&sheets, 0, face, &projections)?;
            let weld = ProjectionWeld {
                projections: site.projections,
                normal: site.normal,
                thicknesses: site.sheets.iter().map(|x| x.thickness).collect(),
                // the dimple on the picked face, the first sheet's outer face
                dimple: Some(SpotSide::Lower),
            };
            built.bodies.extend(projection_weld(&weld)?.into_iter().flatten().map(|x| x.body));
            built.bodies.extend(places.iter().filter_map(|&(_, at)| mark_below(body, face, at, &sheets, d)));
        }
    }
    if built.bodies.is_empty() {
        return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`"));
    }
    Ok(built)
}

/// A spot's mark under two flat sheets lying one over the other, so the weld is seen from below
/// as well: a thin disc of diameter `d` on the lower sheet's far face, straight under `at` on face
/// `face` of the top sheet `top`. `None` for any other stack (more sheets, a face that is not
/// flat or not parallel to the top sheet's).
fn mark_below(top: &Body, face: usize, at: [f64; 3], sheets: &[&Body], d: f64) -> Option<Body> {
    let [_, lower] = sheets else { return None };
    let n = top.face_normal_at(face, at.into()).ok().flatten()?;
    let n = [n.x, n.y, n.z];
    let into = vscale(n, -1.0);
    let hits = lower.face_hits_by_ray(vadd(at, vscale(n, 0.01)), into).ok()?;
    let far = hits.iter().max_by(|x, y| x.distance.total_cmp(&y.distance))?;
    lower.planar_face(far.face)?;
    let (p, out) = on_face(lower, far.face, far.point, 0.05)?;
    if dot(out, into) < 0.999 {
        return None;
    }
    solidcraft_kernel::cylinder(p.into(), out.into(), d / 2.0, MARK_HEIGHT).ok()
}

/// A spot's mark on face `face` of `body` at `at`: a thin disc of diameter `d`.
fn spot_mark(body: &Body, face: usize, at: [f64; 3], d: f64) -> Result<Body> {
    let n = body.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
    Ok(solidcraft_kernel::cylinder(at.into(), n, d / 2.0, MARK_HEIGHT)?)
}

/// A seam's straight path from one click on the top sheet's face (`click`), or from one of its
/// edges: through the click, along the nearest straight edge of the face and as long as it, kept
/// `inset` from its ends; an edge picked is moved `inset` onto the face. With a part standing
/// under the sheet (`web`: a stake weld), the path runs along the web's middle instead.
fn seam_path(body: &Body, face: usize, click: [f64; 3], from_edge: Option<usize>, web: Option<&Body>, inset: f64) -> Option<([f64; 3], [f64; 3])> {
    let _span = solidcraft_profile::span("weld", "seam_path");
    let n = body.face_normal_at(face, click.into()).ok().flatten()?;
    let n = [n.x, n.y, n.z];
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let along = |p: [f64; 3], d: [f64; 3], t: f64| [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t];
    let unit = |v: [f64; 3]| {
        let len = dot(v, v).sqrt();
        (len > 1e-9).then(|| v.map(|c| c / len))
    };
    let adjacency = body.edge_faces_and_points();
    // the straight edges of the face: their two ends
    let ends = |e: usize| {
        let (faces, pts) = adjacency.get(e)?;
        let (a, b) = (pts.first()?, pts.last()?);
        faces.contains(&(face as u32)).then_some(([a.x, a.y, a.z], [b.x, b.y, b.z]))
    };
    // a part standing under the sheet: along its longest edge that runs level with the sheet,
    // through the middle of the part
    if let Some(web) = web {
        let pts: Vec<[f64; 3]> = web.edge_faces_and_points().into_iter().flat_map(|(_, pts)| pts.into_iter().map(|v| [v.x, v.y, v.z])).collect();
        let dir = web
            .edge_faces_and_points()
            .iter()
            .filter_map(|(_, pts)| {
                let (a, b) = (pts.first()?, pts.last()?);
                let v = [b.x - a.x, b.y - a.y, b.z - a.z];
                let len = dot(v, v).sqrt();
                (len > 1e-6 && (dot(v, n) / len).abs() < 0.01).then_some((len, v.map(|c| c / len)))
            })
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, d)| d)?;
        let side = cross(n, dir);
        let spread = |d: [f64; 3]| {
            let (lo, hi) = pts.iter().map(|p| dot(sub(*p, click), d)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
            (lo, hi)
        };
        let ((u0, u1), (v0, v1), (h0, h1)) = (spread(dir), spread(side), spread(n));
        // standing (deeper than it is thick): a web; lying flat under the sheet it is a lap
        if h1 - h0 > v1 - v0 && u1 - u0 > 2.0 * inset {
            let mid = along(click, side, (v0 + v1) / 2.0);
            return Some((along(mid, dir, u0 + inset), along(mid, dir, u1 - inset)));
        }
    }
    let (a, b) = match from_edge {
        Some(e) => ends(e)?,
        None => (0..adjacency.len()).filter_map(ends).filter(|(a, b)| unit(sub(*b, *a)).is_some()).min_by(|x, y| {
            to_segment(click, [x.0, x.1]).total_cmp(&to_segment(click, [y.0, y.1]))
        })?,
    };
    let dir = unit(sub(b, a))?;
    let length = dot(sub(b, a), dir);
    if length <= 2.0 * inset {
        return None;
    }
    // off the edge onto the face: through the click, or `inset` in from an edge picked
    let foot = along(a, dir, dot(sub(click, a), dir));
    let off = match from_edge {
        None => sub(click, foot),
        Some(_) => {
            // towards the middle of the face
            let all: Vec<[f64; 3]> = (0..adjacency.len()).filter_map(ends).flat_map(|(a, b)| [a, b]).collect();
            let k = all.len().max(1) as f64;
            let middle = all.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
            let inward = sub(middle, along(a, dir, dot(sub(middle, a), dir)));
            unit(inward)?.map(|c| c * inset)
        }
    };
    let start = along(a, dir, inset);
    let end = along(a, dir, length - inset);
    Some(([start[0] + off[0], start[1] + off[1], start[2] + off[2]], [end[0] + off[0], end[1] + off[1], end[2] + off[2]]))
}

fn seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "seam");
    let all = picked(s, "line", parts)?;
    let mut area = picked(s, "area", parts)?;
    let w = size(s, "w")?;
    // the sheet the seam is on: the first face picked, else the largest flat face at the first
    // edge picked; picks on other parts name the sheets (or the web) under it
    let Some(lead) = all.first().copied() else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs a click on the top sheet (or two for its start and end)"));
    };
    let sheet = parts[lead.part].1;
    let face = if lead.edge {
        let adjacency = sheet.edge_faces_and_points();
        let faces = adjacency.get(lead.index).map(|(fs, _)| fs.clone()).unwrap_or_default();
        faces
            .into_iter()
            .map(|f| f as usize)
            .filter(|&f| sheet.planar_face(f).is_some())
            .max_by(|x, y| sheet.face_area(*x).ok().flatten().unwrap_or(0.0).total_cmp(&sheet.face_area(*y).ok().flatten().unwrap_or(0.0)))
            .ok_or(WeldBuildRefusal::Picks("the edge picked for a seam weld is on no flat face"))?
    } else {
        lead.index
    };
    area.extend(all.iter().filter(|p| p.part != lead.part).copied());
    let own: Vec<Picked> = all.iter().filter(|p| p.part == lead.part && !p.edge && p.index == face).copied().collect();
    let line: Vec<Picked> = if own.len() >= 2 {
        own
    } else {
        // one click, or an edge: the path worked out from it
        let click = at(&lead)?;
        // the part under the click: the one picked, else the first the click's line into the stack meets
        let web = area
            .iter()
            .find(|p| p.part != lead.part)
            .map(|p| parts[p.part].1)
            .or_else(|| spot_stack(lead.part, face, &[], click, parts).ok().and_then(|under| under.get(1).copied()))
            // a click a little beside a part standing under the sheet: that part
            .or_else(|| web_under(parts, lead.part, face, click).and_then(|o| parts.get(o).map(|p| p.1)));
        let (from, to) = seam_path(sheet, face, click, lead.edge.then_some(lead.index), web, w)
            .ok_or(WeldBuildRefusal::Picks("no straight run found for the seam: click its start and its end on the top sheet"))?;
        vec![Picked { part: lead.part, index: face, at: Some(from), edge: false }, Picked { part: lead.part, index: face, at: Some(to), edge: false }]
    };
    let [first, rest @ ..] = &line[..] else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs a click on the top sheet (or two for its start and end)"));
    };
    let start = at(first)?;
    let path = rest.iter().map(|p| Ok(SeamPiece::Line { to: at(p)? })).collect::<Result<Vec<_>>>()?;
    let (order, mut sheets) = stack(&line, &area, parts);
    let mut picked_sheet = place(&order, first.part);
    // the top sheet alone picked: the sheets (or the web) under the path's start, as for a spot
    if sheets.len() < 2 {
        sheets = spot_stack(first.part, first.index, &[], start, parts)?;
        picked_sheet = 0;
    }
    let w = size(s, "w")?;
    // no sheet lapped under the path, a web standing under the skin instead: a stake weld into
    // it, whatever the process chosen (`None` where the two parts are no skin on a web)
    let stake = |shape: FusionShape| -> Option<Result<BuiltWeld>> {
        let [one, other] = sheets[..] else { return None };
        let (skin, web) = if picked_sheet == 0 { (one, other) } else { (other, one) };
        let site = stake_site(skin, first.index, web, start, &path, w, StakeTolerances::DEFAULT).ok()?;
        let weld = StakeWeld { start: site.start, path: site.path, normal: site.normal, skin: site.skin, depth: site.skin, width: w, shape };
        Some(match stake_weld(&weld, skin, web) {
            Ok(stake) => {
                let notices = site.notices.into_iter().map(WeldNotice::Stake).chain(stake.notices.into_iter().map(WeldNotice::Seam)).collect();
                Ok(BuiltWeld { bodies: stake.pieces.into_iter().map(|x| x.body).collect(), notices })
            }
            Err(e) => Err(e.into()),
        })
    };
    match heat(s)? {
        Heat::Resistance => {
            let site = match seam_site(&sheets, picked_sheet, first.index, start, &path, w) {
                Ok(site) => site,
                Err(e) => return stake(FusionShape::Tapered).unwrap_or(Err(e.into())),
            };
            let weld = SeamWeld {
                start: site.start,
                path: site.path,
                normal: site.normal,
                thicknesses: site.sheets.iter().map(|x| x.thickness).collect(),
                width: w,
                look: SeamLook::Band,
                room: site.room,
            };
            let seam = seam_weld(&weld)?;
            Ok(BuiltWeld {
                bodies: seam.pieces.into_iter().map(|x| x.body).collect(),
                notices: seam.notices.into_iter().map(WeldNotice::Seam).collect(),
            })
        }
        Heat::Fusion(shape) => match fusion_seam_site(&sheets, picked_sheet, first.index, start, &path, w) {
            Ok(site) => {
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.start, path: site.path, normal: site.normal, thicknesses, width: w, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                Ok(BuiltWeld {
                    bodies: f.pieces.into_iter().map(|x| x.body).collect(),
                    notices: f.notices.into_iter().map(WeldNotice::Seam).collect(),
                })
            }
            Err(e) => stake(shape).unwrap_or(Err(e.into())),
        },
        Heat::Projection => Err(WeldBuildRefusal::NotBuiltYet("a projection weld along a seam's path")),
    }
}

fn plug(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "plug");
    let hole = picked(s, "hole", parts)?;
    let area = picked(s, "area", parts)?;
    // the hole found from what was clicked; else the picks as they are, for the builder to say
    // what keeps them from naming a hole
    let (top, below, wall) = match plug_site(&hole, &area, parts)? {
        Some(site) => site,
        None => plug_as_picked(&hole, &area, parts)?,
    };
    let h = s.size.get("h").copied().unwrap_or(PROPOSED_CROWN);
    let face = match s.face.as_str() {
        "convex" => PlugFace::Convex { height: h, shape: None },
        "concave" => PlugFace::Concave { depth: h, shape: None },
        _ => PlugFace::Flush,
    };
    let p = plug_weld(parts[top].1, parts[below].1, wall, &PlugStyle { face, fill: PlugFill::Full })?;
    Ok(BuiltWeld { bodies: vec![p.body], notices: p.gap.map(|gap| WeldNotice::PlugGap { gap }).into_iter().collect() })
}

/// A plug weld's top part, the part below and a face of its hole, found from what was clicked:
/// the hole's wall or a step in it, an edge of the hole (its rim on the plate's top or bottom
/// face too), or the face of the plate the hole opens onto, alone or with a face of the part
/// below (seen through the hole, say), in any order. With no part below picked it is the part
/// nearest under the hole, within [`BELOW_REACH`]. None: the picks name no hole so.
fn plug_site(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<Option<(usize, usize, usize)>> {
    let all: Vec<Picked> = hole.iter().chain(area).copied().collect();
    let named_parts = named(&[&all]);
    for top in named(&[hole]) {
        let body = parts[top].1;
        let adjacency = body.edge_faces_and_points();
        // the faces each pick on this part names: its face, or the faces its edge lies between
        let own: Vec<(Vec<usize>, &Picked)> = hole
            .iter()
            .filter(|p| p.part == top)
            .map(|p| {
                let faces: Vec<usize> = if p.edge {
                    adjacency.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect())
                } else {
                    vec![p.index]
                };
                (faces, p)
            })
            .collect();
        let others: Vec<usize> = named_parts.iter().copied().filter(|&i| i != top).collect();
        let picked_below = !others.is_empty();
        let candidates: Vec<usize> = if picked_below { others } else { (0..parts.len()).filter(|&i| i != top).collect() };
        let mut best: Option<(f64, usize, usize)> = None;
        for below in candidates {
            // (a part that cannot be read, a mesh say, has no hole over it)
            let Ok(holes) = crate::weld_plug::plug_holes(body, parts[below].1) else { continue };
            let through: Vec<[f64; 3]> = all.iter().filter(|p| p.part == below).filter_map(|p| p.at).collect();
            let Some(k) = hole_named(body, &holes, &own, &through)? else { continue };
            let Some(&wall) = holes[k].faces.first() else { continue };
            let gap = if picked_below { 0.0 } else { distance(parts[below].1, holes[k].at) };
            if gap <= BELOW_REACH && best.is_none_or(|(d, _, _)| gap < d) {
                best = Some((gap, below, wall));
            }
        }
        if let Some((_, below, wall)) = best {
            return Ok(Some((top, below, wall)));
        }
    }
    Ok(None)
}

/// Which of `holes` (of the top part `body`, over one part below) the picks name. `own`: the
/// faces each pick on the top part names, with the pick; `through`: the points picked on the
/// part below. A face of a hole names it. A face of the plate the holes open onto names the one
/// hole there; of several, the one nearest a point of `through` seen straight up through it,
/// else nearest a point picked on the plate. None: the picks name none of them.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a plate with several holes and no point that says which.
fn hole_named(
    body: &Body,
    holes: &[crate::weld_plug::PlugHole],
    own: &[(Vec<usize>, &Picked)],
    through: &[[f64; 3]],
) -> Result<Option<usize>> {
    for (faces, _) in own {
        if let Some(k) = holes.iter().position(|h| faces.iter().any(|f| h.faces.contains(f))) {
            return Ok(Some(k));
        }
    }
    let on_plate = |k: usize, faces: &[usize]| faces.iter().any(|f| holes[k].ends.contains(f));
    let onto: Vec<usize> = (0..holes.len()).filter(|&k| own.iter().any(|(faces, _)| on_plate(k, faces))).collect();
    match onto[..] {
        [] => return Ok(None),
        [k] => return Ok(Some(k)),
        _ => {}
    }
    // how far a point is from a hole: from its walls, by the kernel's closest points
    let near = |k: usize, q: [f64; 3]| body.closest_to_point(&holes[k].faces, &[], q).ok().flatten().map(|c| c.distance);
    let mut best: Option<(f64, usize)> = None;
    for &k in &onto {
        for &q in through {
            // seen through the hole: nothing of the plate straight above the point
            let open = body.face_hits_by_ray(q, holes[k].up).is_ok_and(|hits| hits.is_empty());
            if open
                && let Some(d) = near(k, q)
                && best.is_none_or(|(b, _)| d < b)
            {
                best = Some((d, k));
            }
        }
    }
    if best.is_none() {
        for &k in &onto {
            for (faces, p) in own {
                if on_plate(k, faces)
                    && let Some(q) = p.at
                    && let Some(d) = near(k, q)
                    && best.is_none_or(|(b, _)| d < b)
                {
                    best = Some((d, k));
                }
            }
        }
    }
    match best {
        Some((_, k)) => Ok(Some(k)),
        None => Err(WeldBuildRefusal::Picks("the plate has several holes: click the wall or the rim of the one to fill")),
    }
}

/// A plug weld's parts and wall as its picks give them, when no hole is found from them
/// ([`plug_site`]): the first curved face picked, else the first face, in its part, over the
/// other part picked, else the part nearest that face's rim. The builder then says what keeps
/// the face from being a hole's.
fn plug_as_picked(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<(usize, usize, usize)> {
    let no_hole = "no hole found at the picks: click the hole's wall or its rim, or the face of the plate round the hole";
    let faces = || hole.iter().filter(|p| !p.edge);
    let wall = faces().find(|p| parts[p.part].1.planar_face(p.index).is_none()).or(faces().next()).ok_or(WeldBuildRefusal::Picks(no_hole))?;
    let below = match hole.iter().chain(area).find(|p| p.part != wall.part) {
        Some(p) => p.part,
        None => {
            let rim: Vec<[f64; 3]> = parts[wall.part]
                .1
                .edge_faces_and_points()
                .into_iter()
                .filter(|(fs, _)| fs.iter().any(|&f| f as usize == wall.index))
                .flat_map(|(_, pts)| pts.into_iter().map(|v| [v.x, v.y, v.z]))
                .collect();
            (0..parts.len())
                .filter(|&i| i != wall.part)
                .map(|i| (rim.iter().map(|p| distance(parts[i].1, *p)).fold(f64::INFINITY, f64::min), i))
                .filter(|(d, _)| *d <= BELOW_REACH)
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, i)| i)
                .ok_or(WeldBuildRefusal::Picks(no_hole))?
        }
    };
    Ok((wall.part, below, wall.index))
}

/// The two parts a tack or an edge weld joins, and the joints of `kind` found between them that
/// its picks name: each pick's joint, each joint once (several edges picked: a bead on each).
fn joints_between<'a>(
    s: &WeldSettings,
    parts: &[(&str, &'a Body)],
    kind: Option<JointKind>,
    what: &'static str,
) -> Result<([&'a Body; 2], Vec<FoundJoint>)> {
    let _span = solidcraft_profile::span("weld", "joints_between");
    let line = picked(s, "line", parts)?;
    let area = picked(s, "area", parts)?;
    let mut order = named(&[&line, &area]);
    // one part picked: the part nearest the first pick is the other
    if let [a] = order[..]
        && let Some(q) = line.iter().chain(&area).find_map(|p| p.at)
        && let Some((_, b)) = (0..parts.len())
            .filter(|&i| i != a)
            .map(|i| (distance(parts[i].1, q), i))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
    {
        order.push(b);
    }
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks(what));
    };
    let pair = [parts[a].1, parts[b].1];
    // a weld on the stretch of its joint left where another part stands on it (T241: weld all
    // found joints): that stretch, not the whole run through the other part
    if s.stretch.is_some() {
        let joint = crate::weld_joints::joint_of(s, pair, DEFAULT_REACH_MM)?.ok_or(STRETCH_GONE)?;
        return Ok((pair, vec![joint]));
    }
    let all: Vec<Picked> = line.into_iter().chain(area).collect();
    let joints = find_joints(pair, DEFAULT_REACH_MM)?;
    let mut found: Vec<FoundJoint> = Vec::new();
    for p in &all {
        if let Some(j) = nearest(&joints, kind, std::slice::from_ref(p), a)
            && !found.iter().any(|f| f.path == j.path)
        {
            found.push(j.clone());
        }
    }
    if found.is_empty() {
        return Err(WeldBuildRefusal::Picks("no joint found between the two parts picked"));
    }
    Ok((pair, found))
}

fn tack(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "tack");
    let (pair, joints) = joints_between(s, parts, None, "a tack weld needs an edge or a face at the joint of the two parts")?;
    let length = size(s, "l")?;
    let placement = match s.tack_mode.as_str() {
        "count" => {
            let n = size(s, "n")?;
            // validated a whole number; at most what a tack weld takes
            TackPlacement::Count { count: n.clamp(0.0, 1e6) as usize, length }
        }
        "points" => TackPlacement::Points { length, points: fixed(s, "point") },
        _ => TackPlacement::Pitch { length, pitch: size(s, "e")? },
    };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for joint in &joints {
        let t = tack_weld(&TackJoint::found(pair, joint)?, &placement)?;
        built.bodies.extend(t.bodies);
        built.notices.extend(t.notices.into_iter().map(WeldNotice::Tack));
    }
    Ok(built)
}

/// How many layers a surfacing weld is built in (n; one where none is given, twenty at most).
fn surfacing_layers(s: &WeldSettings) -> usize {
    match s.size.get("n") {
        Some(&n) if n.is_finite() && n >= 1.5 => (n.round().min(20.0)) as usize,
        _ => 1,
    }
}

fn edge(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "edge");
    let what = "an edge weld joins two plates standing face to face: pick an edge or a face of one at their flush ends";
    let (pair, joints) = joints_between(s, parts, Some(JointKind::Flush), what)?;
    let face = match (s.face.as_str(), s.size.get("h")) {
        ("flat", _) => Some(EdgeFace::Flush),
        ("convex", Some(&height)) => Some(EdgeFace::Convex { height }),
        _ => None,
    };
    let mut runs = Vec::new();
    for joint in &joints {
        let weld = edge_weld_found(pair, joint, face, s, level)?;
        runs.push(crate::weld_edge::EdgeRun { edge: weld, path: joint.path, normal: joint.air });
    }
    // picks whose runs meet end to end are one weld that runs round the plates' corner; runs
    // that close a loop are a weld all around, with no ends
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for (e, closed) in crate::weld_edge::edge_welds_joined(runs)? {
        built.bodies.push(e.body);
        built.notices.extend(e.notices.into_iter().map(WeldNotice::Edge));
        if closed {
            built.notices.push(WeldNotice::AllAround);
        }
    }
    Ok(built)
}

fn surfaced(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "surfaced");
    // (faces only: an edge's point lies on two faces, and the wrong one could be surfaced)
    let area: Vec<Picked> = picked(s, "area", parts)?.into_iter().filter(|p| !p.edge).collect();
    let [part] = named(&[&area])[..] else {
        return Err(WeldBuildRefusal::Picks("a surfacing weld needs face picks on one part in `area`"));
    };
    let points = area.iter().map(at).collect::<Result<Vec<_>>>()?;
    let rows = s.size.get("w").map(|&width| Rows { width, overlap: s.overlap.map_or(ROW_OVERLAP, |o| o / width), along: None });
    let style = SurfacingStyle { thickness: size(s, "t")?, layers: surfacing_layers(s), edges: LayerEdges::Rounded, rows };
    let f = surfacing(parts[part].1, &points, None, &style, s, level)?;
    Ok(BuiltWeld { bodies: f.layers, notices: f.notices.into_iter().map(WeldNotice::Surfacing).collect() })
}

fn stud(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "stud");
    let ring = picked(s, "ring", parts)?;
    let base = picked(s, "point", parts)?.into_iter().chain(picked(s, "area", parts)?).find(|p| !p.edge && ring.iter().all(|r| r.part != p.part));
    // a flat face clicked and nothing else: a stud of size `d` placed at the click; a point
    // picked (a vertex, a sketch point) and nothing else: a stud placed at it, on the face it is on
    let lone_flat = matches!(ring[..], [r] if !r.edge && parts[r.part].1.planar_face(r.index).is_some());
    let (ring, base) = if base.is_none() && lone_flat { (Vec::new(), ring.first().copied()) } else { (ring, base) };
    let base = base.or_else(|| {
        let q = *fixed(s, "point").first().filter(|_| ring.is_empty())?;
        let part = (0..parts.len()).find(|&i| distance(parts[i].1, q) <= TOUCH)?;
        let index = parts[part].1.face_within(q.into(), TOUCH).ok().flatten()?;
        Some(Picked { part, index, at: Some(q), edge: false })
    });
    // the stud alone picked: it stands on the part nearest its pick, on that part's nearest face
    let base = base.or_else(|| {
        let r = ring.first()?;
        let q = r.at?;
        (0..parts.len())
            .filter(|&i| i != r.part)
            .filter_map(|i| parts[i].1.nearest_face(q.into()).map(|(d, f)| (i, d, f)))
            .filter(|&(_, d, _)| d <= BELOW_REACH)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(part, _, index)| Picked { part, index, at: Some(q), edge: false })
    });
    let Some(base) = base else {
        return Err(WeldBuildRefusal::Picks("a stud weld needs the face it stands on in `point` or `area`"));
    };
    let process = match s.process.as_deref() {
        Some(p) if p.starts_with("784") => StudProcess::ShortCycle,
        Some(p) if p.starts_with("786") => StudProcess::TipIgnition,
        _ => StudProcess::DrawnArc,
    };
    let plate = parts[base.part].1;
    let stud = match ring[..] {
        [r] if r.edge => stud_site_from_edge(parts[r.part].1, r.index, plate, base.index, process, None, s, level)?,
        [r] => stud_site_from_side(parts[r.part].1, r.index, plate, base.index, process, None, s, level)?,
        [] => stud_site_at_point(plate, base.index, at(&base)?, size(s, "d")?, process, None, s, level)?,
        _ => return Err(WeldBuildRefusal::Picks("a stud weld takes one pick of its stud in `ring`")),
    };
    Ok(BuiltWeld { bodies: vec![stud.body], notices: stud.notices.into_iter().map(WeldNotice::Stud).collect() })
}

/// The weld type picks on two parts mean, from the joints found between them (the Weld panel
/// picks it as the parts are clicked): the face rising from an inside corner, or its edge, a
/// fillet; a face beside a flush joint, or its edge, a butt weld when the parts lie side by side
/// and an edge weld when they stand face to face; flat faces of both, square to one direction and
/// at no joint picked, a spot weld on lapped sheets. `picked`: (part 0 or 1, record index, edge).
/// None: the picks name none of these.
pub fn joint_weld_type(parts: [&Body; 2], picked: &[(usize, usize, bool)]) -> Option<&'static str> {
    let has = |part: usize, index: usize, edge: bool| picked.iter().any(|&p| p == (part, index, edge));
    let joints = find_joints(parts, DEFAULT_REACH_MM).ok()?;
    for j in joints.iter().filter(|j| j.kind == JointKind::InsideCorner) {
        let rising = j.faces[1];
        if has(rising.part, rising.face, false) || has(j.edge.0, j.edge.1, true) {
            return Some("fillet");
        }
    }
    for j in joints.iter().filter(|j| j.kind == JointKind::Flush) {
        if j.faces.iter().any(|f| has(f.part, f.face, false)) || has(j.edge.0, j.edge.1, true) {
            return Some(if standing_face_to_face(parts[j.faces[0].part], j) { "edge" } else { "butt" });
        }
    }
    // flat faces of both parts square to one direction: level with each other, plates side by
    // side (a butt weld across a gap too wide for a joint to be found); at different levels,
    // lapped sheets (a spot weld)
    let plane = |part: usize, index: usize| {
        let p = parts.get(part)?.planar_face(index)?;
        let n = cross([p.x.x, p.x.y, p.x.z], [p.y.x, p.y.y, p.y.z]);
        let len = dot(n, n).sqrt();
        (len > 0.0).then(|| (n.map(|c| c / len), [p.origin.x, p.origin.y, p.origin.z]))
    };
    if picked.iter().any(|p| p.2) {
        return None;
    }
    let faces: Vec<_> = picked.iter().map(|&(part, index, _)| (part, plane(part, index))).collect();
    let both = faces.iter().any(|f| f.0 == 0) && faces.iter().any(|f| f.0 == 1);
    let (n, o) = faces.first().and_then(|f| f.1)?;
    let square = faces.iter().all(|f| f.1.is_some_and(|(m, _)| dot(n, m).abs() > 0.999));
    if !(both && square) {
        return None;
    }
    let level = faces.iter().all(|f| f.1.is_some_and(|(_, q)| dot(n, [q[0] - o[0], q[1] - o[1], q[2] - o[2]]).abs() <= TOUCH));
    Some(if level { "butt" } else { "spot" })
}

/// How far blended toes run out over the plates when the weld gives no overlap (mm).
const BLEND_OVERLAP: f64 = 2.0;

/// How far from a single pick the parts it may be welded to are looked for (mm).
const NEIGHBOUR_REACH: f64 = 25.0;

/// The weld type the picks mean ([`joint_weld_type`]): `picks` are (part name, record index,
/// edge, point picked) among `parts`. Picks on one part only: the joint they name with a part
/// near the first pick, if any.
pub fn weld_type_for(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<&'static str> {
    let _span = solidcraft_profile::span("weld", "weld_type_for");
    let part_of = |name: &str| parts.iter().position(|(n, _)| *n == name);
    let mut named: Vec<usize> = Vec::new();
    for p in picks {
        let i = part_of(p.0)?;
        if !named.contains(&i) {
            named.push(i);
        }
    }
    let on = |a: usize, b: usize| -> Vec<(usize, usize, bool)> {
        picks
            .iter()
            .filter_map(|p| match part_of(p.0) {
                Some(i) if i == a => Some((0, p.1, p.2)),
                Some(i) if i == b => Some((1, p.1, p.2)),
                _ => None,
            })
            .collect()
    };
    // a face looking across a gap at another part (a bevel, a groove's wall, a square end, a
    // tube's bevelled end) and none of its part's two large sides: a butt weld in that groove,
    // whatever else is picked
    let across = |p: &(&str, usize, bool, [f64; 3])| {
        !p.2 && part_of(p.0).is_some_and(|i| !two_largest(parts[i].1).contains(&p.1) && looks_across(parts, i, p.1, p.3))
    };
    if picks.iter().any(across) {
        return Some("butt");
    }
    // a curved face (a rod's or a tube's side) and another part: a fillet round it, whatever
    // flat joint lies under its foot
    let round = picks.iter().any(|p| !p.2 && part_of(p.0).is_some_and(|i| parts[i].1.planar_face(p.1).is_none()));
    if round && named.len() >= 2 {
        return Some("fillet");
    }
    let found = match named[..] {
        [a, b, ..] => joint_weld_type([parts[a].1, parts[b].1], &on(a, b)),
        [a] => {
            let at = picks.first()?.3;
            (0..parts.len())
                .filter(|&o| o != a && distance(parts[o].1, at) <= NEIGHBOUR_REACH)
                .find_map(|o| joint_weld_type([parts[a].1, parts[o].1], &on(a, o)))
        }
        [] => None,
    };
    // no joint named: a curved face (a rod's side) and a face of another part, a fillet around
    // it; a curved face of one part alone (a hole's wall), a plug weld; edges of one part alone,
    // a fillet in its inside corner. Flat faces of one part alone name no type (spot, seam and
    // surfacing all start so): the type chosen stays.
    found.or_else(|| {
        let curved = picks.iter().any(|p| !p.2 && part_of(p.0).is_some_and(|i| parts[i].1.planar_face(p.1).is_none()));
        // a flat face of one part looking across a gap at a part beside it (a bevel, a groove's
        // wall): a butt weld in the groove between them
        if let [a] = named[..]
            && !curved
            && picks.iter().any(|p| !p.2 && part_of(p.0) == Some(a) && looks_across(parts, a, p.1, p.3))
        {
            return Some("butt");
        }
        // a flat face of a sheet with another part standing on its edge under the click (a web
        // under a skin): a seam weld through the sheet into it, a stake weld
        if let [a] = named[..]
            && !curved
            && picks.iter().all(|p| !p.2)
            && let Some(first) = picks.first()
            && web_under(parts, a, first.1, first.3).is_some()
        {
            return Some("seam");
        }
        match (named.len(), curved) {
            (0, _) => None,
            (1, true) => Some("plug"),
            (_, true) => Some("fillet"),
            (1, false) if picks.iter().any(|p| p.2) => Some("fillet"),
            _ => None,
        }
    })
}

/// Whether face `face` of part `part` looks at another part near `at` (a point on the face): a
/// millimetre out along its normal is clearly nearer that part than a millimetre in, as on a
/// bevel or a groove's wall, and not on a face that only lies beside the part.
fn looks_across(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> bool {
    let Some(n) = parts[part].1.face_normal_at(face, at.into()).ok().flatten() else { return false };
    let step = |t: f64| [at[0] + n.x * t, at[1] + n.y * t, at[2] + n.z * t];
    let stepped = (0..parts.len()).filter(|&o| o != part).any(|o| {
        let other = parts[o].1;
        let here = distance(other, at);
        here > TOUCH && here <= NEIGHBOUR_REACH && distance(other, step(1.0)) - distance(other, step(-1.0)) < -1.2
    });
    if stepped {
        return true;
    }
    // a bevel of a wide V: the step above stays small there, but the face still looks towards
    // the other part from where it was clicked, and it is not one of its part's two large sides
    let body = parts[part].1;
    let n = [n.x, n.y, n.z];
    let looks = (0..parts.len()).filter(|&o| o != part).any(|o| {
        let other = parts[o].1;
        let Some((d, g)) = other.nearest_face(at.into()) else { return false };
        if d <= TOUCH || d > NEIGHBOUR_REACH {
            return false;
        }
        let Some((w, _)) = on_face(other, g, at, d + 0.01) else { return false };
        vunit(vsub(w, at)).is_some_and(|dir| dot(n, dir) > 0.05)
    });
    looks && !two_largest(body).contains(&face)
}

/// How far beside a part standing under a sheet a click on the sheet may be for a seam to be
/// laid over that part (mm).
const WEB_REACH: f64 = 5.0;

/// The part standing on its edge under face `face` of sheet `part` near `at`, a point on that
/// face (a web under a skin: the joint of a stake weld). Straight through the sheet from `at`,
/// or within [`WEB_REACH`] beside it, the part touches the sheet's far side with a flat face
/// that looks back at the sheet and is none of the part's own two large sides (those touching
/// are a lapped sheet's).
fn web_under(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> Option<usize> {
    let sheet = parts.get(part)?.1;
    sheet.planar_face(face)?;
    let (_, out) = on_face(sheet, face, at, 0.1)?;
    let into = vscale(out, -1.0);
    // where the line into the sheet leaves it: its far side straight under the click
    let hits = sheet.face_hits_by_ray(vadd(at, vscale(out, 0.01)), into).ok()?;
    let under = hits.iter().find(|h| h.distance > 0.01 + TOUCH)?.point;
    (0..parts.len()).filter(|&o| o != part).find(|&o| {
        let web = parts[o].1;
        let Some((d, near)) = web.nearest_face(under.into()) else { return false };
        if d > WEB_REACH {
            return false;
        }
        // the part's point nearest the click lies against the sheet's far side
        let Some((edge, _)) = on_face(web, near, under, d + 0.01) else { return false };
        if dot(vsub(edge, under), into).abs() > TOUCH {
            return false;
        }
        // a little way onto the part from there, so the face found is the one against the sheet
        // and not a side face that ends at the same edge
        let probe = vunit(vsub(edge, under)).map_or(under, |dir| vadd(edge, vscale(dir, 0.2)));
        let Some((gap, g)) = web.nearest_face(probe.into()) else { return false };
        gap <= TOUCH
            && web.planar_face(g).is_some()
            && on_face(web, g, probe, 0.1).is_some_and(|(_, n)| dot(n, into) < -0.999)
            && !two_largest(web).contains(&g)
    })
}

/// The two largest faces of `body`: a plate's two sides.
fn two_largest(body: &Body) -> Vec<usize> {
    let mut faces: Vec<(f64, usize)> = (0..body.face_count()).map(|f| (body.face_area(f).ok().flatten().unwrap_or(0.0), f)).collect();
    faces.sort_by(|x, y| y.0.total_cmp(&x.0));
    faces.into_iter().take(2).map(|(_, f)| f).collect()
}

/// How near the other plate a groove face must come (mm).
const GROOVE_REACH: f64 = 60.0;

/// One side of a plate's groove: its outer face there, and its groove faces from that face on.
type GrooveSide = (usize, Vec<usize>);

/// What one plate shows of a groove.
struct PlateRead {
    /// Each groove face with its edges' points and each point's distance from the other plate.
    gap: Vec<(usize, Vec<([f64; 3], f64)>)>,
    /// The faces beside the groove faces, the plate's ends left out: the face, its normal, how
    /// wide the groove is where they meet, and its middle (round an axis: the point of it the
    /// normal is taken at).
    beside: Vec<(usize, [f64; 3], f64, [f64; 3])>,
    /// Each flat groove face: the face, its normal and a point of it.
    flat: Vec<(usize, [f64; 3], [f64; 3])>,
    /// A joint that runs round an axis (tubes end to end): a point on the axis and its direction.
    round: Option<([f64; 3], [f64; 3])>,
}

/// How far a flat groove face may look to a side and still stand square to its plate: the sine
/// of its lean, about 1°.
const SQUARE_FACE: f64 = 0.02;

/// The arrow side's direction of a groove: one way for flat plates; for tubes end to end, out
/// from their axis (`sign` 1) or in to it (-1), all the way round.
#[derive(Clone, Copy)]
enum Up {
    Along([f64; 3]),
    Round { origin: [f64; 3], axis: [f64; 3], sign: f64 },
}

impl Up {
    /// How high `p` lies towards the arrow side.
    fn level(self, p: [f64; 3]) -> f64 {
        match self {
            Up::Along(up) => dot(p, up),
            Up::Round { origin, axis, sign } => {
                let out = from_axis(origin, axis, p);
                sign * dot(out, out).sqrt()
            }
        }
    }

    /// How far a face with normal `n` at its point `p` looks to the arrow side: 1 straight at
    /// it, -1 straight away from it.
    fn facing(self, n: [f64; 3], p: [f64; 3]) -> f64 {
        match self {
            Up::Along(up) => dot(n, up),
            Up::Round { origin, axis, sign } => vunit(from_axis(origin, axis, p)).map_or(0.0, |out| sign * dot(n, out)),
        }
    }
}

/// The way out to `p` from the axis through `origin` along the unit `axis`.
fn from_axis(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    let v = vsub(p, origin);
    vsub(v, vscale(axis, dot(v, axis)))
}

/// The groove faces of plate `body` across from plate `other`, read from the two plates: the
/// faces joined to the one nearest the other plate that look towards it, are none of the plate's
/// two large sides and do not reach the plate's far end. `None` where the plate shows no such
/// face (plates touching, a T joint's through part) or the joint does not run straight.
fn read_plate(body: &Body, other: &Body) -> Option<PlateRead> {
    let _span = solidcraft_profile::span("weld", "read_plate");
    let adjacency = body.edge_faces_and_points();
    let count = body.face_count();
    let has = |fs: &[u32], f: usize| fs.iter().any(|&g| g as usize == f);
    let points_of = |f: usize| -> Vec<([f64; 3], f64)> {
        adjacency
            .iter()
            .filter(|(fs, _)| has(fs, f))
            .flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z]))
            .map(|p| (p, distance(other, p)))
            .collect()
    };
    let points: Vec<Vec<([f64; 3], f64)>> = (0..count).map(points_of).collect();
    let middle = |f: usize| -> Option<[f64; 3]> {
        let pts = points.get(f)?;
        if pts.is_empty() {
            return None;
        }
        let k = pts.len() as f64;
        Some(pts.iter().fold([0.0; 3], |s, (p, _)| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]))
    };
    // a point of a face and its normal there: at the middle of its edges' points, else (a ring
    // wider than the reach round its middle) at the first of them
    let at_face = |f: usize| -> Option<([f64; 3], [f64; 3])> {
        middle(f).and_then(|m| on_face(body, f, m, GROOVE_REACH)).or_else(|| {
            let (p, _) = points.get(f)?.first()?;
            on_face(body, f, *p, TOUCH)
        })
    };
    // how far the plate reaches from the other one: its far end
    let far = points.iter().flatten().map(|(_, d)| *d).filter(|d| d.is_finite()).fold(0.0, f64::max);
    let margin = (0.02 * far).max(0.5);
    let sides = two_largest(body);
    // 1: a groove face; 2: a face lying against the other plate (a closed root), no groove face
    // itself but the groove faces above and below it are joined through it; 0: neither
    let fits = |f: usize| -> u8 {
        if sides.contains(&f) {
            return 0;
        }
        let Some(pts) = points.get(f) else { return 0 };
        let reach = pts.iter().map(|(_, d)| *d).fold(f64::NEG_INFINITY, f64::max);
        let nearest = pts.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
        if !(reach < far - margin && nearest <= GROOVE_REACH) {
            return 0;
        }
        let Some((v, n)) = at_face(f) else { return 0 };
        let d = distance(other, v);
        if !d.is_finite() {
            return 0;
        }
        if d <= TOUCH {
            return 2;
        }
        // it looks towards the other plate: a short step out of it comes nearer that plate
        // (measured to the plate itself, not to the face of it that is nearest: across a U or
        // a J the two plates' round faces lie on one cylinder, and the point is on that
        // cylinder but on none of the other plate's face)
        let step = 0.5 * d.min(1.0);
        u8::from(distance(other, vadd(v, vscale(n, step))) < d - 0.05 * step)
    };
    let class: Vec<u8> = (0..count).map(fits).collect();
    let fitting: Vec<usize> = (0..count).filter(|&f| class.get(f) == Some(&1)).collect();
    let closed: Vec<usize> = (0..count).filter(|&f| class.get(f) == Some(&2)).collect();
    // from the one nearest the other plate, through the edges they share
    let nearest_of = |f: usize| points.get(f).map_or(f64::INFINITY, |pts| pts.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min));
    let start = fitting.iter().copied().min_by(|x, y| nearest_of(*x).total_cmp(&nearest_of(*y)))?;
    let mut faces = vec![start];
    let mut at = 0;
    while let Some(&f) = faces.get(at) {
        at += 1;
        for (fs, _) in adjacency.iter().filter(|(fs, _)| has(fs, f)) {
            for g in fs.iter().map(|&g| g as usize) {
                if (fitting.contains(&g) || closed.contains(&g)) && !faces.contains(&g) {
                    faces.push(g);
                }
            }
        }
    }
    faces.retain(|f| fitting.contains(f));
    // the joint's direction: from end to end of the longest edge of the groove faces. A closed
    // one (a ring) has none: the joint runs round an axis, and the plate has no ends beside it
    let (_, run) = adjacency
        .iter()
        .filter(|(fs, _)| faces.iter().any(|&f| has(fs, f)))
        .filter_map(|(_, pts)| {
            let (a, b) = (pts.first()?, pts.last()?);
            let length: f64 = pts
                .windows(2)
                .map(|w| match w {
                    [p, q] => {
                        let d = [q.x - p.x, q.y - p.y, q.z - p.z];
                        dot(d, d).sqrt()
                    }
                    _ => 0.0,
                })
                .sum();
            Some((length, [b.x - a.x, b.y - a.y, b.z - a.z]))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))?;
    let along = vunit(run);
    let mut beside = Vec::new();
    for f in (0..count).filter(|f| !faces.contains(f) && !closed.contains(f)) {
        let shared: Vec<f64> = adjacency
            .iter()
            .filter(|(fs, _)| has(fs, f) && faces.iter().any(|&g| has(fs, g)))
            .flat_map(|(_, pts)| pts.iter().map(|v| distance(other, [v.x, v.y, v.z])))
            .collect();
        if shared.is_empty() {
            continue;
        }
        let Some(m) = middle(f) else { continue };
        let Some((v, n)) = at_face(f) else { continue };
        // an end of the plate, square to the joint's direction
        if along.is_some_and(|d| dot(n, d).abs() >= 0.5) {
            continue;
        }
        beside.push((f, n, shared.iter().sum::<f64>() / shared.len() as f64, if along.is_some() { m } else { v }));
    }
    // a joint round an axis: the one its groove faces and the faces beside them are turned
    // about, as the weld round it is built
    let round = match along {
        Some(_) => None,
        None => {
            let turned: Vec<(&Body, usize)> = faces.iter().copied().chain(beside.iter().map(|c| c.0)).map(|f| (body, f)).collect();
            match solidcraft_kernel::common_axis(&turned) {
                Ok(solidcraft_kernel::CommonAxis::About { origin, axis, .. }) => Some((origin, axis)),
                _ => return None,
            }
        }
    };
    let flat = faces.iter().filter(|&&f| body.planar_face(f).is_some()).filter_map(|&f| at_face(f).map(|(v, n)| (f, n, v))).collect();
    let gap = faces.into_iter().map(|f| (f, points.get(f).cloned().unwrap_or_default())).collect();
    Some(PlateRead { gap, beside, flat, round })
}

/// One plate's groove faces by level along `up`: the ones opening up, the ones where the plate
/// comes nearest the other one (a root face, a square end), and the ones opening down. A flat
/// face that stands square to the plate and comes nearest the other plate opens to no side,
/// however much of it the other plate's groove leaves bare (the square plate beside a bevel, a
/// J or a K).
fn plate_levels(read: &PlateRead, up: Up) -> [Vec<usize>; 3] {
    let nearest = read.gap.iter().flat_map(|(_, pts)| pts.iter().map(|(_, d)| *d)).fold(f64::INFINITY, f64::min);
    let waist: Vec<f64> = read.gap.iter().flat_map(|(_, pts)| pts.iter().filter(|(_, d)| *d <= nearest + 0.05).map(|(p, _)| up.level(*p))).collect();
    let (lo, hi) = (waist.iter().copied().fold(f64::INFINITY, f64::min), waist.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let (mut top, mut root, mut bottom) = (Vec::new(), Vec::new(), Vec::new());
    for (f, pts) in &read.gap {
        let levels = pts.iter().map(|(p, _)| up.level(*p));
        let (min, max) = (levels.clone().fold(f64::INFINITY, f64::min), levels.fold(f64::NEG_INFINITY, f64::max));
        let square = pts.iter().any(|(_, d)| *d <= nearest + 0.05) && read.flat.iter().any(|(g, n, p)| g == f && up.facing(*n, *p).abs() < SQUARE_FACE);
        if square {
            root.push(*f);
        } else if min >= hi - 0.01 {
            top.push(*f);
        } else if max <= lo + 0.01 {
            bottom.push(*f);
        } else {
            root.push(*f);
        }
    }
    [top, root, bottom]
}

/// The arrow side's direction of a groove read from its two plates: out of the face beside the
/// groove faces where the groove opens widest; where it opens the same both ways (X, K), the
/// side nearer the pick `near`, else the upper one. Round an axis (tubes end to end) that face
/// is the tubes' outside or their bore, and the direction is out from the axis or in to it.
fn arrow_up(ra: &PlateRead, rb: &PlateRead, near: Option<[f64; 3]>) -> Option<Up> {
    let lead = if rb.gap.len() > ra.gap.len() { rb } else { ra };
    let widest = lead.beside.iter().map(|c| c.2).fold(f64::NEG_INFINITY, f64::max);
    let level: Vec<&(usize, [f64; 3], f64, [f64; 3])> = lead.beside.iter().filter(|c| c.2 >= widest - 0.1).collect();
    let away = |m: [f64; 3], q: [f64; 3]| dot(vsub(m, q), vsub(m, q));
    let arrow = match near {
        Some(q) if level.len() > 1 => level.iter().min_by(|x, y| away(x.3, q).total_cmp(&away(y.3, q)))?,
        _ => level.iter().max_by(|x, y| x.3[2].total_cmp(&y.3[2]))?,
    };
    // (a face square to the axis beside a ring of faces, a disc in a hole, is an arrow side
    // like a flat plate's)
    if let Some((origin, axis)) = lead.round
        && let Some(out) = vunit(from_axis(origin, axis, arrow.3))
        && dot(arrow.1, out).abs() > 0.5
    {
        return Some(Up::Round { origin, axis, sign: dot(arrow.1, out).signum() });
    }
    Some(Up::Along(arrow.1))
}

/// How far the faces `faces` of a plate's groove reach along `up`, from the lowest of their
/// points to the highest.
fn level_span(read: &PlateRead, faces: &[usize], up: Up) -> f64 {
    let levels = read.gap.iter().filter(|(f, _)| faces.contains(f)).flat_map(|(_, pts)| pts.iter().map(|(p, _)| up.level(*p)));
    let (lo, hi) = levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l), hi.max(l)));
    if hi >= lo { hi - lo } else { 0.0 }
}

/// The shape of the groove the picks' joint shows, one of [`crate::weld::GROOVES`], read from the
/// two plates' groove faces ([`read_plate`]): `picks` as for [`weld_type_for`]. A plate is
/// prepared where it has faces opening to a side; curved ones make a U or a J, a root face
/// higher than a third of the groove a Y or an HY, faces opening both ways an X or a K. `None`
/// where no groove is read.
pub fn groove_shape_for(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<&'static str> {
    let part_of = |name: &str| parts.iter().position(|(n, _)| *n == name);
    let first = picks.first()?;
    let a = part_of(first.0)?;
    let b = picks.iter().filter_map(|p| part_of(p.0)).find(|&i| i != a).or_else(|| {
        (0..parts.len())
            .filter(|&o| o != a)
            .map(|o| (distance(parts[o].1, first.3), o))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, o)| o)
    })?;
    let (ra, rb) = (read_plate(parts[a].1, parts[b].1)?, read_plate(parts[b].1, parts[a].1)?);
    let up = arrow_up(&ra, &rb, Some(first.3))?;
    // one plate: whether it opens up, down, has a curved groove face, and how high its root is
    // against its whole groove
    let shown = |read: &PlateRead, body: &Body| {
        let [top, root, bottom] = plate_levels(read, up);
        let all: Vec<usize> = read.gap.iter().map(|(f, _)| *f).collect();
        // a face that is not straight across the joint: between flat plates one that is not
        // flat; round an axis one that is no plane, cylinder or cone (a tube's bevel is a cone)
        let bent = |f: usize| match read.round {
            Some(_) => !matches!(face_surface(body, f), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })),
            None => body.planar_face(f).is_none(),
        };
        let curved = top.iter().chain(&bottom).any(|&f| bent(f));
        // (a square plate is all root: only a plate that is cut has a root face to measure)
        let cut = !(top.is_empty() && bottom.is_empty());
        let high_root = cut && !root.is_empty() && level_span(read, &root, up) > level_span(read, &all, up) / 3.0;
        (!top.is_empty(), !bottom.is_empty(), curved, high_root)
    };
    let (pa, pb) = (shown(&ra, parts[a].1), shown(&rb, parts[b].1));
    let prepared = |p: (bool, bool, bool, bool)| p.0 || p.1;
    let double = |p: (bool, bool, bool, bool)| p.0 && p.1;
    let both = prepared(pa) && prepared(pb);
    Some(if !prepared(pa) && !prepared(pb) {
        "square"
    } else if double(pa) || double(pb) {
        if both { "x" } else { "k" }
    } else if pa.2 || pb.2 {
        if both { "u" } else { "j" }
    } else if pa.3 || pb.3 {
        if both { "y" } else { "hy" }
    } else if both {
        "v"
    } else {
        "bevel"
    })
}

/// [`groove_shape_for`] for a butt weld's settings: the shape of the groove its picks name, as
/// the two plates are cut. `None` for another weld type, or picks that name no pair of plates.
pub fn groove_shape_of(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<&'static str> {
    let _span = solidcraft_profile::span("weld", "groove_shape_of");
    if settings.weld_type != "butt" {
        return None;
    }
    let groove = picked(settings, "groove", parts).ok()?;
    let picks: Vec<(&str, usize, bool, [f64; 3])> = groove.iter().filter_map(|p| Some((parts.get(p.part)?.0, p.index, p.edge, p.at?))).collect();
    groove_shape_for(parts, &picks)
}

/// The arrow side and the other side of one plate's groove, `up` the arrow side's direction:
/// its outer face on each, and its groove faces from there. The faces above where the plate
/// comes nearest the other one open to the arrow side, the ones below to the other side, and
/// the ones at that level (a root face, a square end) belong to the arrow side; the other side
/// takes them where nothing opens to it (a V welded from its root, a square gap).
fn plate_sides(read: &PlateRead, up: Up) -> [Option<GrooveSide>; 2] {
    let outer = |sign: f64| {
        read.beside
            .iter()
            .filter(|c| sign * up.facing(c.1, c.3) > 0.5)
            .max_by(|x, y| (sign * up.facing(x.1, x.3)).total_cmp(&(sign * up.facing(y.1, y.3))))
            .map(|c| c.0)
    };
    let [top, root, bottom] = plate_levels(read, up);
    let arrow: Vec<usize> = top.iter().chain(&root).copied().collect();
    let other = if bottom.is_empty() { root } else { bottom };
    [
        outer(1.0).filter(|_| !arrow.is_empty()).map(|o| (o, arrow)),
        outer(-1.0).filter(|_| !other.is_empty()).map(|o| (o, other)),
    ]
}

/// A groove of several faces a plate (a V with a root face, Y, U, J, X, K), read from the two
/// plates whatever was picked: for each plate its arrow side and its other side ([`plate_sides`]).
/// The arrow side is where the groove opens widest; where it opens the same both ways (X, K),
/// the side nearer the pick `near`, else the upper one. `None` for a joint with one groove face
/// a plate (a square gap, a plain V), which the picks say on their own.
fn groove_sides(a: &Body, b: &Body, near: Option<[f64; 3]>) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let (ra, rb) = (read_plate(a, b)?, read_plate(b, a)?);
    // (one curved face a plate counts between flat plates only: a tube's one bevel is the
    // picks' own, turned about its axis)
    let flat = |body: &Body| two_largest(body).into_iter().all(|f| body.planar_face(f).is_some());
    let curved = |read: &PlateRead, body: &Body| read.gap.iter().any(|(f, _)| body.planar_face(*f).is_none());
    if ra.gap.len() < 2 && rb.gap.len() < 2 && !(flat(a) && flat(b) && (curved(&ra, a) || curved(&rb, b))) {
        return None;
    }
    let up = arrow_up(&ra, &rb, near)?;
    let mut sides = [plate_sides(&ra, up), plate_sides(&rb, up)];
    // a groove open to the arrow side only has the gap at its root on the other side: none
    // where one plate's root stands much higher than the other's (the square plate beside a
    // bevel or a J), which a bead from there would cross at a slant
    let one_way = plate_levels(&ra, up)[2].is_empty() && plate_levels(&rb, up)[2].is_empty();
    let height = |read: &PlateRead, side: &Option<GrooveSide>| side.as_ref().map(|(_, faces)| level_span(read, faces, up));
    if one_way
        && let (Some(ha), Some(hb)) = (height(&ra, &sides[0][1]), height(&rb, &sides[1][1]))
        && ha.max(hb) > 1.5 * ha.min(hb) + 0.1
    {
        sides[0][1] = None;
        sides[1][1] = None;
    }
    Some(sides)
}

/// Whether the part at flush joint `j` stands face to face with the other (edge joint: it is
/// deeper along the joint's open side than it is wide across the joint) rather than side by side
/// (butt joint), from where its flat faces lie along those two directions. Exact, no mesh.
fn standing_face_to_face(part: &Body, j: &FoundJoint) -> bool {
    let along = [j.path[1][0] - j.path[0][0], j.path[1][1] - j.path[0][1], j.path[1][2] - j.path[0][2]];
    let across = cross(along, j.air);
    let len = dot(across, across).sqrt();
    if len <= 0.0 {
        return false;
    }
    let across = across.map(|c| c / len);
    let spread = |dir: [f64; 3]| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for f in 0..part.face_count() {
            if let Ok(Some(l)) = part.face_square_level(f, dir.into(), j.path[0].into()) {
                lo = lo.min(l.level);
                hi = hi.max(l.level);
            }
        }
        if hi >= lo { hi - lo } else { 0.0 }
    };
    let (deep, wide) = (spread(j.air), spread(across));
    deep > wide
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
#[path = "weld_build_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
