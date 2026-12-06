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
//! | plug      | `hole`: the hole's wall in the top part; `area`: the part below, else it is found under the hole |
//! | tack      | `line` / `area`: faces of the two parts (the joint is found between them); `point`: fixed points (points mode) |
//! | edge      | `area` / `line`: faces of the two plates (the flush joint is found between them)          |
//! | surfacing | `area`: face picks on the one part surfaced                                              |
//! | stud      | `ring`: the stud's foot edge or side face (none: a stud of size `d` at the point); `point` / `area`: the face it stands on |

use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, Contour, FillOptions, KernelError};

use crate::weld::WeldSettings;
use crate::weld_edge::{EdgeFace, EdgeNotice, EdgeRefusal, edge_weld_found};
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
    /// The weld asks for its passes, which are shown on straight grooves only for now.
    PassesNotShown,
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

/// Builds the weld `settings` describe (a [`crate::weld::WeldRecord`]'s settings) among `parts`,
/// each with the name its picks give it. The parts are only read.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for picks that do not say where the weld goes,
/// [`WeldBuildRefusal::PartMissing`] for a pick naming a part not among `parts`,
/// [`WeldBuildRefusal::NoSize`] for a size the type needs, [`WeldBuildRefusal::NotBuiltYet`] for
/// what no builder takes yet; the builder's refusal otherwise.
pub fn build_weld(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let s = settings;
    let level = level(s);
    let mut built = match s.weld_type.as_str() {
        "fillet" => fillet(s, parts, level)?,
        "butt" => return butt(s, parts),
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
            let on_face = |q: [f64; 3]| parts[part].1.point_lies_on_face(index, q.into(), TOUCH).ok().flatten().map(|v| [v.x, v.y, v.z]);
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

fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    if s.spans.is_some() {
        return Err(WeldBuildRefusal::NotBuiltYet("a fillet weld's spans from the saved weld"));
    }
    let line = picked(s, "line", parts)?;
    let mut picks = Vec::new();
    let mut first_face = None;
    for p in &line {
        let point = at(p)?;
        match (p.edge, first_face.take()) {
            (true, None) => picks.push(FilletPick::Edge(point)),
            (false, None) => first_face = Some(point),
            (false, Some(first)) => picks.push(FilletPick::Faces([first, point])),
            (true, Some(_)) => return Err(WeldBuildRefusal::Picks("a fillet's face picks come in pairs")),
        }
    }
    if first_face.is_some() || picks.is_empty() {
        return Err(WeldBuildRefusal::Picks("a fillet needs edge picks or pairs of face picks in `line`"));
    }
    let mut order = named(&[&line]);
    // edges of one part only: the parts touching them are the ones it is welded to (an edge
    // where two separate parts meet names only the part it was clicked on)
    if let [first] = order[..]
        && line.iter().all(|p| p.edge)
    {
        let points: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at).collect();
        order.extend((0..parts.len()).filter(|&i| i != first && points.iter().any(|&q| distance(parts[i].1, q) <= BELOW_REACH)));
    }
    let one_pick = picks.len() == 1;
    // the size the weld is given by (`size_by_leg`: z, else a), the other one when only it is saved
    let (z, a) = (s.size.get("z").map(|&z| FilletSize::Legs([z, z])), s.size.get("a").map(|&a| FilletSize::Throat(a)));
    let size = match (s.size.get("z1"), s.size.get("z2")) {
        (Some(&z1), Some(&z2)) => FilletSize::Legs([z1, z2]),
        _ => {
            let given = if s.size_by_leg { z.or(a) } else { a.or(z) };
            given.ok_or(WeldBuildRefusal::NoSize("a or z"))?
        }
    };
    let h = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    let face = match s.face.as_str() {
        "convex" => FilletFace::Convex { height: h },
        "concave" => FilletFace::Concave { depth: h },
        _ => FilletFace::Flat,
    };
    let end = match s.ends.as_str() {
        "tapered" => End::Taper,
        "rounded" => End::Round,
        _ => End::Square,
    };
    let attempt = |size: FilletSize| {
        fillet_weld(&FilletWeld {
            part: parts[order[0]].1,
            others: order[1..].iter().map(|&i| parts[i].1).collect(),
            picks: picks.clone(),
            size,
            face,
            other_side: s.side == "other",
            spans: Vec::new(),
            ends: [end; 2],
            family: Family::of(&s.symbol_standard),
            level,
        })
    };
    use crate::weld_fillet::FilletRefusal as R;
    let mut built = attempt(size);
    // a size that does not fit the joint: the largest of a few smaller ones that does (weld
    // playground; the joint's own refusals, which the gap builder below takes, are kept)
    if matches!(&built, Err(e) if !matches!(e, R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) {
        let smaller = |k: f64| match size {
            FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
            FilletSize::Throat(a) => FilletSize::Throat(a * k),
        };
        if let Some(fits) = [0.75, 0.5, 0.35, 0.25].into_iter().find_map(|k| attempt(smaller(k)).ok()) {
            built = Ok(fits);
        }
    }
    match built {
        Ok(f) => Ok(BuiltWeld { bodies: vec![f.body], notices: f.notices.into_iter().map(WeldNotice::Fillet).collect() }),
        // two parts apart, one joint picked: the fillet across the gap between them (flat faces
        // only for now); the gap builder takes one joint, so more picks keep the refusal
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 2 && one_pick => {
            let pair = [parts[order[0]].1, parts[order[1]].1];
            let legs = match size {
                FilletSize::Legs([z1, z2]) if z1 == z2 => z1,
                // shortcut: the legs of a throat taken at a right angle; the gap's joints are planar
                FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
                FilletSize::Legs(_) => return Err(e.into()),
            };
            let joints = find_joints(pair, DEFAULT_REACH_MM)?;
            let Some(joint) = nearest(&joints, Some(JointKind::InsideCorner), &line, order[0]) else {
                return Err(e.into());
            };
            let options = FillOptions { face: contour(s), second_face: None, depth: None };
            let f = fillet_weld_between(pair, joint, legs, &options, s, level)?;
            Ok(BuiltWeld { bodies: vec![f.body], notices: f.notices.into_iter().map(WeldNotice::FilletApart).collect() })
        }
        Err(e) => Err(e.into()),
    }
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

fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let mut groove = picked(s, "groove", parts)?;
    let area = picked(s, "area", parts)?;
    // one plate picked (its bevel, say): the other is the part nearest across the gap, its face
    // nearest the pick as its pick
    if let [a] = named(&[&groove])[..]
        && let Some(q) = groove.iter().find_map(|p| p.at)
    {
        let across = (0..parts.len())
            .filter(|&i| i != a)
            .filter_map(|i| parts[i].1.nearest_face(q.into()).map(|(d, f)| (i, d, f)))
            .filter(|&(_, d, _)| d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((part, _, index)) = across {
            groove.push(Picked { part, index, at: None, edge: false });
        }
    }
    let order = named(&[&groove]);
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs faces or edges of two plates in `groove`"));
    };
    let outer = |part: usize| area.iter().filter(|p| p.part == part).map(|p| p.index).collect::<Vec<_>>();
    let other_side = s.side == "other";
    let ((oa, fa), (ob, fb)) =
        (plate(parts[a].1, &groove, a, outer(a), parts[b].1, other_side)?, plate(parts[b].1, &groove, b, outer(b), parts[a].1, other_side)?);
    if s.add_fillet {
        return Err(WeldBuildRefusal::NotBuiltYet("a butt weld's added fillet from the saved weld"));
    }
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    // blended toes: a convex face running out over the plates by the overlap (T142)
    let face = if s.blend_toes {
        Contour::ConvexBlended { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) }
    } else {
        contour(s)
    };
    let options = FillOptions { face, second_face: None, depth };
    let passes_not_shown = || if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
    let groove_notes = |notes: Vec<WeldNote>| notes.into_iter().map(WeldNotice::Groove).chain(passes_not_shown()).collect();
    // a joint with no groove (square ends touching): its flat mark on each side it has
    let unmarked = |ng: Box<NoGroove>| -> Result<BuiltWeld> {
        let mut bodies = vec![ng.mark(&ng.arrow, ng.arrow.mark_width(), MARK_HEIGHT)?];
        if let Some(other) = &ng.other {
            bodies.push(ng.mark(other, other.mark_width(), MARK_HEIGHT)?);
        }
        Ok(BuiltWeld { bodies, notices: groove_notes(ng.notes) })
    };
    let backing = picked(s, "backing", parts)?;
    if oa.len() > 1 || ob.len() > 1 {
        if !backing.is_empty() {
            return Err(WeldBuildRefusal::NotBuiltYet("a bent groove on a backing strip"));
        }
        let picks = [&BentPick { part: parts[a].1, faces: &fa, outer: &oa }, &BentPick { part: parts[b].1, faces: &fb, outer: &ob }];
        let g = bent_groove_weld(picks, &options)?;
        let notices = groove_notes(g.notes());
        return Ok(BuiltWeld { bodies: vec![g.body], notices });
    }
    let [Some(&oa0), Some(&ob0)] = [oa.first(), ob.first()] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs each plate's face on the arrow side"));
    };
    let (left, right) = (GroovePick { part: parts[a].1, faces: &fa, outer: oa0 }, GroovePick { part: parts[b].1, faces: &fb, outer: ob0 });
    let mut touching = vec![parts[a].1, parts[b].1];
    let g = match backing.first() {
        Some(strip) => {
            touching.push(parts[strip.part].1);
            match groove_weld_on_backing([&left, &right], &options, Backing { part: parts[strip.part].1, face: strip.index }) {
                Ok(g) => g,
                Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
                Err(e) => return Err(e.into()),
            }
        }
        None => match groove_weld([&left, &right], &options) {
            Ok(g) => g,
            Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
            // round tubes end to end: the groove turned about their axis
            Err(e @ (GrooveRefusal::OuterFaceNotPlane { .. } | GrooveRefusal::GrooveFaceNotStraight { .. })) => {
                let Ok(r) = revolved_groove_weld([&left, &right], &options) else {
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
        let bodies = weld_passes(&g.body, &g.frame, &touching, layout)?.into_iter().map(|p| p.body).collect();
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
    let faces_other = |f: usize| {
        let Some(pl) = body.planar_face(f) else { return false };
        let n = cross([pl.x.x, pl.x.y, pl.x.z], [pl.y.x, pl.y.y, pl.y.z]);
        let len = dot(n, n).sqrt();
        let pts: Vec<[f64; 3]> = edges_of(f).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])).collect();
        if len <= 0.0 || pts.is_empty() {
            return false;
        }
        let k = pts.len() as f64;
        let o = pts.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
        let step = |t: f64| distance(other, [o[0] + n[0] / len * t, o[1] + n[1] / len * t, o[2] + n[2] / len * t]);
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
                ns.iter().copied().filter(|&g| shared_far(f, g).is_finite()).max_by(|x, y| shared_far(f, *x).total_cmp(&shared_far(f, *y)))
            } else {
                // a square gap: the plate's two sides are its largest neighbours; the arrow side
                // is the upper one (Z up), the other side the lower one
                let largest = ns.iter().map(|&g| area(g)).fold(0.0, f64::max);
                let height = |g: usize| {
                    let (sum, n) = edges_of(g).flat_map(|(_, pts)| pts.iter().map(|v| v.z)).fold((0.0, 0usize), |(s, n), z| (s + z, n + 1));
                    if n == 0 { 0.0 } else { sum / n as f64 }
                };
                let sides = ns.iter().copied().filter(|&g| area(g) >= 0.99 * largest);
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
    match heat(s)? {
        Heat::Resistance => {
            for &(face, at) in &places {
                let (site, sheets) = site(at, face, true)?;
                let style = spot_look(s).style().within(d, site.room);
                built.bodies.extend(spot_weld_on(&sheets, &site, d, style)?.into_iter().map(|x| x.body));
            }
        }
        Heat::Fusion(shape) => {
            for &(face, at) in &places {
                let (site, _) = site(at, face, false)?;
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.at, path: Vec::new(), normal: site.normal, thicknesses, width: d, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                built.bodies.extend(f.pieces.into_iter().map(|x| x.body));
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
        }
    }
    if built.bodies.is_empty() {
        return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`"));
    }
    Ok(built)
}

fn seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let line = picked(s, "line", parts)?;
    let area = picked(s, "area", parts)?;
    let [first, rest @ ..] = &line[..] else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs its path's corners as face picks in `line`"));
    };
    if rest.is_empty() || line.iter().any(|p| p.edge || p.part != first.part || p.index != first.index) {
        return Err(WeldBuildRefusal::Picks("a seam weld's path is two or more points picked on one face"));
    }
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
    match heat(s)? {
        Heat::Resistance => {
            let site = seam_site(&sheets, picked_sheet, first.index, start, &path, w)?;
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
            // no sheet lapped under the path: a stake weld into the web standing under the skin
            Err(e) if sheets.len() == 2 => {
                let (skin, web) = (sheets[picked_sheet], sheets[1 - picked_sheet]);
                let Ok(site) = stake_site(skin, first.index, web, start, &path, w, StakeTolerances::DEFAULT) else {
                    return Err(e.into());
                };
                let weld = StakeWeld { start: site.start, path: site.path, normal: site.normal, skin: site.skin, depth: site.skin, width: w, shape };
                let stake = stake_weld(&weld, skin, web)?;
                let notices = site.notices.into_iter().map(WeldNotice::Stake).chain(stake.notices.into_iter().map(WeldNotice::Seam)).collect();
                Ok(BuiltWeld { bodies: stake.pieces.into_iter().map(|x| x.body).collect(), notices })
            }
            Err(e) => Err(e.into()),
        },
        Heat::Projection => Err(WeldBuildRefusal::NotBuiltYet("a projection weld along a seam's path")),
    }
}

fn plug(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let hole = picked(s, "hole", parts)?;
    let area = picked(s, "area", parts)?;
    if hole.iter().any(|p| p.edge) {
        return Err(WeldBuildRefusal::Picks("a plug weld is picked on its hole's wall (a face), not an edge"));
    }
    // the wall: the first curved face picked, else the first face
    let mut wall = *hole
        .iter()
        .find(|p| parts[p.part].1.planar_face(p.index).is_none())
        .or(hole.first())
        .ok_or(WeldBuildRefusal::Picks("a plug weld needs its hole's wall in `hole`"))?;
    // a slot's flat side picked: its wall is the round end beside it
    let body = parts[wall.part].1;
    if body.planar_face(wall.index).is_some() {
        let round = body.edge_faces_and_points().into_iter().find_map(|(fs, _)| {
            fs.contains(&(wall.index as u32)).then(|| fs.iter().map(|&f| f as usize).find(|&f| f != wall.index && body.planar_face(f).is_none()))?
        });
        if let Some(index) = round {
            wall.index = index;
            wall.at = None;
        }
    }
    let top = parts[wall.part].1;
    // the part below: the other part picked, else the part nearest the hole's rim (the wall alone is enough)
    let below = match hole.iter().chain(&area).find(|p| p.part != wall.part) {
        Some(p) => p.part,
        None => {
            let rim: Vec<[f64; 3]> = top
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
                .ok_or(WeldBuildRefusal::Picks("no part found under the hole: pick a face of the part below too"))?
        }
    };
    let h = s.size.get("h").copied().unwrap_or(PROPOSED_CROWN);
    let face = match s.face.as_str() {
        "convex" => PlugFace::Convex { height: h, shape: None },
        "concave" => PlugFace::Concave { depth: h, shape: None },
        _ => PlugFace::Flush,
    };
    let p = plug_weld(top, parts[below].1, wall.index, &PlugStyle { face, fill: PlugFill::Full })?;
    Ok(BuiltWeld { bodies: vec![p.body], notices: p.gap.map(|gap| WeldNotice::PlugGap { gap }).into_iter().collect() })
}

/// The two parts a tack or an edge weld joins, and the joint of `kind` found between them that
/// its picks name.
fn joint_between<'a>(
    s: &WeldSettings,
    parts: &[(&str, &'a Body)],
    kind: Option<JointKind>,
    what: &'static str,
) -> Result<([&'a Body; 2], FoundJoint)> {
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
    let all: Vec<Picked> = line.into_iter().chain(area).collect();
    let joints = find_joints(pair, DEFAULT_REACH_MM)?;
    let joint = nearest(&joints, kind, &all, a).cloned().ok_or(WeldBuildRefusal::Picks("no joint found between the two parts picked"))?;
    Ok((pair, joint))
}

fn tack(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let (pair, joint) = joint_between(s, parts, None, "a tack weld needs faces of the two parts it joins")?;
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
    let t = tack_weld(&TackJoint::found(pair, &joint)?, &placement)?;
    Ok(BuiltWeld { bodies: t.bodies, notices: t.notices.into_iter().map(WeldNotice::Tack).collect() })
}

fn edge(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let what = "an edge weld from the saved weld joins two plates: faces of both in `area`";
    let (pair, joint) = joint_between(s, parts, Some(JointKind::Flush), what)?;
    let face = match (s.face.as_str(), s.size.get("h")) {
        ("flat", _) => Some(EdgeFace::Flush),
        ("convex", Some(&height)) => Some(EdgeFace::Convex { height }),
        _ => None,
    };
    let e = edge_weld_found(pair, &joint, face, s, level)?;
    Ok(BuiltWeld { bodies: vec![e.body], notices: e.notices.into_iter().map(WeldNotice::Edge).collect() })
}

fn surfaced(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let area = picked(s, "area", parts)?;
    let [part] = named(&[&area])[..] else {
        return Err(WeldBuildRefusal::Picks("a surfacing weld needs face picks on one part in `area`"));
    };
    let points = area.iter().map(at).collect::<Result<Vec<_>>>()?;
    let rows = s.size.get("w").map(|&width| Rows { width, overlap: s.overlap.map_or(ROW_OVERLAP, |o| o / width), along: None });
    let style = SurfacingStyle { thickness: size(s, "t")?, layers: 1, edges: LayerEdges::Rounded, rows };
    let f = surfacing(parts[part].1, &points, None, &style, s, level)?;
    Ok(BuiltWeld { bodies: f.layers, notices: f.notices.into_iter().map(WeldNotice::Surfacing).collect() })
}

fn stud(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let ring = picked(s, "ring", parts)?;
    let base = picked(s, "point", parts)?.into_iter().chain(picked(s, "area", parts)?).find(|p| !p.edge && ring.iter().all(|r| r.part != p.part));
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
        match (named.len(), curved) {
            (0, _) => None,
            (1, true) => Some("plug"),
            (_, true) => Some("fillet"),
            (1, false) if picks.iter().any(|p| p.2) => Some("fillet"),
            _ => None,
        }
    })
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
