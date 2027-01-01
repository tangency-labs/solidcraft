//! Butt welds on a touching mitre (B18 SM45, decided 18 Dec): two parts cut on one plane, their
//! cut faces touching (two mitred angles). The seam is where the first part's cut meets its outer
//! skin: up the upright, round the bend, along the bottom. One body centred on the mitre plane
//! runs the whole seam. At each station its section lies square to the seam (round a bend, fanned
//! about the line where the bend's end sections meet, so no two cross: [`stations`]), `a` across the mitre
//! (towards the first part) and `b` out of the parts:
//!
//! - [`MitreFace::Mark`] (Standard and Flat): the flush mark, the thinner plate's thickness across (5 mm
//!   on plates over 10 mm, as a square butt's), [`MARK_HEIGHT`] off both skins;
//! - [`MitreFace::Convex`]: an arc through the toes (each on its part's skin `w / 2` from the mitre
//!   plane) and the crest, `h` out from the seam along the bisector of the two skins; on an inside
//!   corner `h` out from the line between the toes, which lies farther out than the seam;
//! - [`MitreFace::Blended`]: from each skin `w / 2 + o` from the mitre plane, all but tangent to it
//!   ([`RUN_OUT_LIFT`]), to the crest, level there; it starts under the skin ([`RUN_DEPTH`]), so no
//!   edge of it lies on a skin.
//!
//! Each section reaches a little into both parts ([`DIP`]); the sections are lofted seam edge by
//! seam edge (two on a straight edge, [`BEND_STATIONS`] round a curved one), joined (one loft
//! through every station where the kernel will not join them), and both parts cut away, so the
//! bead sits on the skins. Nothing writes to a part.
//!
//! Cut faces a gap apart (parallel, AlexanderMech 18 Dec): the bead is centred on the gap's middle,
//! each toe its half of the width out from its own part's edge, and the gap is filled through,
//! flush with both inner skins. How wide a gap may be is the butt's standard limit, checked
//! before this is called (`within_gap`: ISO 9692-1:2004 Tables 1 and 2 by groove and thickness).
//!
//! # Not covered
//!
//! A concave face is the caller's refusal (not offered
//! on this joint, AlexanderMech 18 Dec). Cut faces not parallel (a mitre opened into a V) are no
//! mitre here.

use cad_geom::det::DetMath;
use cad_geom::profile::Loop2Geom as _;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, KernelError, boolean, extrude_planar_regions, loft_regions, union_all};

use crate::weld_groove::MARK_HEIGHT;

mod ends;
mod rims;
mod walls;

pub use ends::{seam_goes_on, shaped_ends};
pub(crate) use walls::{WallEdge, corner_gap, hopper_end, wall_edges, wall_seam, walls_weld};

/// The toes' default width across a touching mitre (mm, 18 Dec).
pub const MITRE_TOES: f64 = 4.0;
/// How steeply Blended's run-out comes through each skin at its toe (radians, 5°). shortcut:
/// exactly tangent, the cut by the part finds the bead face and the skin within its zone all along
/// a band at the toe and refuses (SM14); 5° parts them 0.01 mm within 0.1 mm of the toe. Upgrade
/// if the kernel cuts tangent contacts.
pub(crate) const RUN_OUT_LIFT: f64 = 5.0 * std::f64::consts::PI / 180.0;
/// How far Convex's arc runs on past each toe, under its skin (mm along the arc).
const RUN_PAST: f64 = 0.3;
/// How far under its skin Blended's run-out starts (mm), past the toe by this over the lift's
/// slope (0.57 mm): cut away with the part.
const RUN_DEPTH: f64 = 0.05;
/// How far in from a straight seam edge's ends its first graded stations lie (mm): about a
/// bend's station spacing (SM45: 0.6 mm), so one loft through the whole seam keeps its pace.
const GRADE_FIRST: f64 = 0.5;
/// Stations round a curved seam edge.
const BEND_STATIONS: usize = 10;
/// How far each section reaches into the parts below their skins (mm): cut away with them.
const DIP: f64 = 0.1;
/// How far the fill of a gap stops short of the inner skins (mm) where the kernel cuts no part out of a bead that is
/// flush with them ([`sections_lifted`]): twice what a skin is read beside the cut edge, within a built bead's 0.01.
const LIFTED: f64 = 0.02;
/// How far in from each end of the seam its end sections lie (mm), off the parts' end faces.
const END_IN: f64 = 0.01;
/// Cut faces this close lie in one plane (mm); seam edges' ends this close meet.
const TOUCH: f64 = 1e-3;
/// Cut faces farther apart than this are no mitre joint (mm): a sanity bound only, the butt's
/// standard gap (ISO 9692-1 via `max_gap`) refuses well before it.
const GAP_CAP: f64 = 10.0;
/// A skin along the cut leaning off square to it by more than this (cosine) makes the cut a mitre.
const OBLIQUE: f64 = 0.05;
/// A seam that turns by more than this (sine, 6°) from one edge to the next has a sharp corner there: the way a curved
/// edge ends is read off its points, good to a degree.
const SHARP: f64 = 0.1;
/// A seam edge whose points stand this far off its chord at most is straight (mm).
const STRAIGHT: f64 = 1e-4;
/// The most sections the kernel takes in one loft (`loft_regions`).
const LOFT_SECTIONS: usize = 50;

/// A seam: its edges in order, each its points.
type Path = Vec<Vec<[f64; 3]>>;

/// The bead's face on a touching mitre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MitreFace {
    /// Standard and Flat: the flush mark, its toes `w` apart, else as wide as the thinner wall asks.
    Mark { w: Option<f64> },
    /// An arc through the toes `w` apart, its crest `h` out at the seam, or on an inside corner
    /// from the line between the toes.
    Convex { h: f64, w: f64 },
    /// The convex face run out `o` past each toe, tangent to the skins.
    Blended { h: f64, w: f64, o: f64 },
}

/// Why a touching mitre's bead is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MitreRefusal {
    /// The faces are not two flat cut faces touching in one plane with a skin leaning off them.
    #[error("the picked faces are not a touching mitre")]
    NotMitre,
    /// The seam's edges branch or fall apart.
    #[error("the touching mitre's seam does not run as one line of edges")]
    SeamNotOneRun,
    /// No skin of `part` is met `a` mm from the mitre plane at seam point `at`.
    #[error("the {part} part's skin is not found {a:.2} mm from the mitre at {at:?}: try a smaller width")]
    NoSkin { part: &'static str, a: f64, at: [f64; 3] },
    /// The parts cut the whole bead away.
    #[error("the touching mitre's bead lies wholly in the parts")]
    NothingLeft,
    /// The kernel's refusal (the loft, the cut).
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// The walls of a hollow end give different sections, so one bead cannot run round their corners.
    #[error("the walls do not all lean alike, or a corner between them is no plain round, and one bead cannot run on over it")]
    WallsDiffer,
    /// A shaped end's cut is refused.
    #[error(transparent)]
    End(#[from] crate::weld_edge::EdgeRefusal),
}

type Result<T> = std::result::Result<T, MitreRefusal>;

/// Whether face `fa` of `a` and face `fb` of `b` are a touching mitre: both flat, in one plane,
/// facing each other, and a skin of `a` along the cut leaning off square to it (a square butt's
/// end has its skins square).
/// A gap between the cut faces also counts ([`mitre_gap`]).
#[must_use]
pub fn touching_mitre(a: &Body, fa: usize, b: &Body, fb: usize) -> bool {
    mitre_gap(a, fa, b, fb).is_some()
}

/// Whether `a` and `b` stand too far apart for any face of one to be mitred with one of the other ([`mitre_gap`]): told
/// by their boxes, which are kept with them, before any face is read.
pub(crate) fn too_far(a: &Body, b: &Body) -> bool {
    crate::weld_build::boxes_beyond(a, b, GAP_CAP + 2.0 * TOUCH)
}

/// How far apart the cut faces of a mitre stand (0 touching): both flat and parallel, facing
/// each other, at most [`GAP_CAP`] apart, and skins of `a` along the cut leaning off it both ways,
/// one coming to a sharp edge (the outside seam) and one to a blunt one (the inside seam): a
/// sheet's face flush against another whose top only slopes (ED26), or a hem's leg running round
/// its bend under the panel (WS3), leans one way only and is no mitre. The faces stand by each
/// other, within [`GAP_CAP`]: another part's face in the same plane elsewhere in the model is no
/// mate (W109: one 5240 mm along SM45's mitre plane was taken for it).
/// `None` for anything else. The butt's standard gap limit is the caller's (`within_gap`).
#[must_use]
pub fn mitre_gap(a: &Body, fa: usize, b: &Body, fb: usize) -> Option<f64> {
    if too_far(a, b) {
        return None;
    }
    let (na, nb, pa, pb) = (normal(a, fa)?, normal(b, fb)?, a.planar_face(fa)?, b.planar_face(fb)?);
    let gap = dot(sub(arr(pb.origin), arr(pa.origin)), na);
    // (the planes first: every face of every part is asked)
    if dot(na, nb) >= -1.0 + 1e-6 || gap <= -TOUCH || gap > GAP_CAP {
        return None;
    }
    let edges = cut_edges(a, fa, na);
    // (the round end of a cone, a reducer's, leans too: no mitre, but a joint round an axis, W681)
    let turned = |e: &CutEdge| {
        use solidcraft_kernel::FaceSurface::{Cone, Sphere, Torus};
        solidcraft_kernel::edge_circle(a, e.edge).is_some()
            && matches!(solidcraft_kernel::face_surface(a, e.skin), Some(Cone { .. } | Sphere { .. } | Torus { .. }))
    };
    let leans = |sharp: bool| edges.iter().any(|e| (if sharp { e.lean < -OBLIQUE } else { e.lean > OBLIQUE }) && !turned(e));
    let mitre = leans(true) && leans(false);
    (mitre && (corner_by(a, fa, b, fb) || corner_by(b, fb, a, fa))).then_some(gap.max(0.0))
}

/// Whether an end of an edge of face `fa` of `a` lies within [`GAP_CAP`] of face `fb` of `b`.
fn corner_by(a: &Body, fa: usize, b: &Body, fb: usize) -> bool {
    a.edge_faces_and_points()
        .iter()
        .filter(|(faces, _)| faces.iter().any(|&g| g as usize == fa))
        .flat_map(|(_, pts)| pts.first().into_iter().chain(pts.last()))
        .any(|&p| b.closest_to_point(&[fb], &[], arr(p)).ok().flatten().is_some_and(|c| c.distance <= GAP_CAP + TOUCH))
}

/// Whether the wall cut at face `fa` of `a` touches the square end `fb` of a wall of `b` that it carries
/// on round a knee, only `a` cut to the angle (B33-6): the skins of `b` its outside and its inside seam run
/// beside, else `None`. Each seam lies less than the wall's thickness from an edge of that end; on a
/// plate's face, or at a plate's edge, one of them does not (a T, a corner joint). Both parts' skins there
/// lie back to back: a root face under a bevel is a groove's.
pub(crate) fn knee(a: &Body, fa: usize, b: &Body, fb: usize) -> Option<[usize; 2]> {
    if mitre_gap(a, fa, b, fb)? > TOUCH {
        return None;
    }
    let (edges, rim) = (outline(cut_edges(a, fa, normal(a, fa)?)), cut_edges(b, fb, normal(b, fb)?));
    let beside = |inside: bool| {
        let seam = seam_seed(&edges, inside)?;
        let (near, skin) = nearest_rim(b, &rim, seam)?;
        (near < thickness(a, &[seam.skin])?).then_some(())?;
        Some((normal(a, seam.skin)?, normal(b, skin)?, skin))
    };
    let ((n, m, outside), (n_in, m_in, inside)) = (beside(false)?, beside(true)?);
    let back = |n: [f64; 3], m: [f64; 3]| dot(n, m) < -1.0 + 1e-6;
    (back(n, n_in) && back(m, m_in)).then_some([outside, inside])
}

/// Of the edges `rim` of a face of `b` those alongside `seam`, the nearest one: how far off, and its skin.
fn nearest_rim(b: &Body, rim: &[CutEdge], seam: &CutEdge) -> Option<(f64, usize)> {
    let way = |e: &CutEdge| unit(sub(e.pts[e.pts.len() - 1], e.pts[0]));
    let middle = scale(add(seam.pts[0], seam.pts[seam.pts.len() - 1]), 0.5);
    let off = |e: &CutEdge| b.closest_to_point(&[], &[e.edge], middle).ok().flatten().map(|c| c.distance);
    let alongside = rim.iter().filter(|e| dot(way(e), way(seam)).abs() > 1.0 - 1e-6);
    alongside.filter_map(|e| Some((off(e)?, e.skin))).min_by(|x, y| x.0.total_cmp(&y.0))
}

/// Whether the sheet cut at face `fa` of `a` stands touching on a plate, its face `fb` of `b` running on past
/// both skins by the sheet's thickness or more: a leaning T, no mitre however its foot is cut (W544).
pub(crate) fn stands_on_face(a: &Body, fa: usize, b: &Body, fb: usize) -> bool {
    if mitre_gap(a, fa, b, fb).is_none_or(|gap| gap > TOUCH) || touching_mitre(b, fb, a, fa) {
        return false;
    }
    let (Some(n), Some(m)) = (normal(a, fa), normal(b, fb)) else { return false };
    let (edges, rim) = (outline(cut_edges(a, fa, n)), cut_edges(b, fb, m));
    let clear = |inside: bool| {
        let seam = seam_seed(&edges, inside);
        seam.and_then(|seam| Some((seam, thickness(a, &[seam.skin])?)))
            .is_some_and(|(seam, t)| nearest_rim(b, &rim, seam).is_none_or(|(near, _)| near >= t))
    };
    clear(false) && clear(true)
}

/// How large the backing run behind parts that touch is beside the weld it lies behind, across and high (AlexanderMech, 24 Dec).
/// A flat one is as high as every mark.
pub(crate) const BACK_SHARE: f64 = 0.75;

/// The face of the backing run behind the weld of face `face` on the mitre `picks`, laid on its seam `inside`: the same
/// shape at [`BACK_SHARE`] of its size.
///
/// # Errors
/// [`MitreRefusal`], where that seam does not run as one.
pub fn back_face(face: MitreFace, picks: [(&Body, usize); 2], inside: bool) -> Result<MitreFace> {
    Ok(match face {
        MitreFace::Convex { h, w } => MitreFace::Convex { h: BACK_SHARE * h, w: BACK_SHARE * w },
        MitreFace::Blended { h, w, o } => MitreFace::Blended { h: BACK_SHARE * h, w: BACK_SHARE * w, o: BACK_SHARE * o },
        MitreFace::Mark { w: Some(w) } => MitreFace::Mark { w: Some(BACK_SHARE * w) },
        MitreFace::Mark { w: None } => {
            let (seams, skins) = seam_paths(picks, inside, &[])?;
            let path = seams.first().ok_or(MitreRefusal::SeamNotOneRun)?;
            let [(a, _), second] = picks;
            let front = mark_width(thinner((a, &skins), second, path).unwrap_or(MITRE_TOES / 2.0));
            MitreFace::Mark { w: Some(BACK_SHARE * front) }
        }
    })
}

/// Whether behind the seams of cut face `fa` of `a` lies the inside of its section: the bore of a hollow one, or
/// a solid one whose seam runs all the way round.
#[must_use]
pub fn back_inside(a: &Body, fa: usize) -> bool {
    let Some(n) = normal(a, fa) else { return false };
    let all = cut_edges(a, fa, n);
    let count = all.len();
    let edges = outline(all);
    edges.len() < count || seam_from(a, &edges, false).is_some_and(|(path, _)| ring(&path))
}

/// How far the ends of the edges of face `fa` of `a` lie from face `fb` of `b`, added up: least for
/// the face it was cut to meet.
pub(crate) fn corners_off(a: &Body, fa: usize, b: &Body, fb: usize) -> f64 {
    a.edge_faces_and_points()
        .iter()
        .filter(|(faces, _)| faces.iter().any(|&g| g as usize == fa))
        .flat_map(|(_, pts)| pts.first().into_iter().chain(pts.last()))
        .map(|&p| b.closest_to_point(&[fb], &[], arr(p)).ok().flatten().map_or(f64::INFINITY, |c| c.distance))
        .sum()
}

/// Which seam of the mitre cut face `fa` of `a` the face `skin` of `a` lies along: `Some(false)`
/// the outside one (the part comes to a sharp edge there), `Some(true)` the inside one, `None`
/// where `skin` meets the cut face square or not at all (the mitre's top or bottom edges).
#[must_use]
pub fn seam_of(a: &Body, fa: usize, skin: usize) -> Option<bool> {
    let n = normal(a, fa)?;
    let edge = cut_edges(a, fa, n).into_iter().find(|e| e.skin == skin && e.lean.abs() > OBLIQUE)?;
    Some(edge.lean > 0.0)
}

/// [`seam_of`] for a face `skin` of `a` that meets the cut square but runs on round a bend into
/// a seam's skin (F5, SM45: an angle's bottom top, round its bend into the upright's inner face):
/// that seam.
#[must_use]
pub fn seam_round_bend(a: &Body, fa: usize, skin: usize) -> Option<bool> {
    let n = normal(a, fa)?;
    let chain = solidcraft_kernel::tangent_face_chain_of_faces(a, &[skin], solidcraft_geom::TANGENT_CHAIN).ok()?;
    cut_edges(a, fa, n).into_iter().find(|e| e.lean.abs() > OBLIQUE && e.skin != skin && chain.contains(&e.skin)).map(|e| e.lean > 0.0)
}

/// Which seam of the mitre cut face `fa` of `a` the face `skin` of `a` belongs to: `Some(false)` the
/// outside one, `Some(true)` the inside one, also where it only runs on into that seam's skin round a
/// bend; `None` for any other face (a flat frame's top).
#[must_use]
pub fn seam_beside(a: &Body, fa: usize, skin: usize) -> Option<bool> {
    let edges = outline(cut_edges(a, fa, normal(a, fa)?));
    [false, true].into_iter().find(|&inside| seam_from(a, &edges, inside).is_some_and(|(_, skins)| skins.contains(&skin)))
}

/// Whether face `skin` of `a` borders its mitre cut face `fa` and belongs to neither seam.
#[must_use]
pub fn square_beside(a: &Body, fa: usize, skin: usize) -> bool {
    normal(a, fa).is_some_and(|n| cut_edges(a, fa, n).iter().any(|e| e.skin == skin)) && seam_beside(a, fa, skin).is_none()
}

/// Whether the outside seam of cut face `fa` of `a` is shorter than an edge square to the cut: a flat
/// bar's, whose joint runs across its top. Not on a hollow section, whose top is a wall's.
#[must_use]
pub fn flat_side_longer(a: &Body, fa: usize) -> bool {
    let Some(n) = normal(a, fa) else { return false };
    let all = cut_edges(a, fa, n);
    let count = all.len();
    let edges = outline(all);
    let (Some((path, out)), Some((_, inn))) = (seam_from(a, &edges, false), seam_from(a, &edges, true)) else { return false };
    let seam: f64 = path.iter().flat_map(|run| run.windows(2)).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum();
    edges.len() == count && edges.iter().any(|e| !out.contains(&e.skin) && !inn.contains(&e.skin) && length(e) > seam + TOUCH)
}

/// Whether the outside seam of cut face `fa` of `a` closes on itself: it is the inside one too.
#[must_use]
pub fn seam_is_ring(a: &Body, fa: usize) -> bool {
    let Some(n) = normal(a, fa) else { return false };
    seam_from(a, &outline(cut_edges(a, fa, n)), false).is_some_and(|(path, _)| ring(&path))
}

/// The edges of cut face `fa` of `a` that its seam runs along where that closes over sharp corners, a box section's (W118).
pub(crate) fn sharp_ring(a: &Body, fa: usize) -> Option<Vec<usize>> {
    let edges = outline(cut_edges(a, fa, normal(a, fa)?));
    let (path, _) = seam_from(a, &edges, false)?;
    (ring(&path) && has_corner(&path)).then(|| edges.iter().map(|e| e.edge).collect())
}

/// The outside or the inside seam along the cut's `edges` on `a`, and the skins beside it.
fn seam_from(a: &Body, edges: &[CutEdge], inside: bool) -> Option<(Path, Vec<usize>)> {
    path_beside(a, edges, seam_seed(edges, inside)?.skin).ok()
}

/// Whether the seam of cut face `fa` of `a` beside its face `skin` closes on itself (a box section
/// with rounded corners): its edges that meet the cut square are the seam's too (W118).
#[must_use]
pub fn seam_closes(a: &Body, fa: usize, skin: usize) -> bool {
    let Some(n) = normal(a, fa) else { return false };
    let edges = outline(cut_edges(a, fa, n));
    edges.iter().any(|e| e.skin == skin) && path_beside(a, &edges, skin).is_ok_and(|(path, _)| ring(&path))
}

/// What [`mitre_weld`] tells of its bead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MitreRun {
    /// It runs all around.
    pub ring: bool,
    /// The height asked and the least built, where an inside bend leaves no room for it (0 or
    /// less: the face is hollow there).
    pub lower: Option<[f64; 2]>,
    /// The part, as picked, the kernel would not cut out of the bead: it runs into that part.
    pub uncut: Option<&'static str>,
    /// The two ends of its seam, where that is one straight line. The bead itself stops [`END_IN`] short of each.
    pub run: Option<[[f64; 3]; 2]>,
    /// The kernel would not make one bead round the sharp corners: each side has its own, ending there.
    pub apart: bool,
}

/// The bead on the touching mitre of face `fa` of `a` and face `fb` of `b`: along the outside
/// seam (where the first part comes to a sharp edge), or the inside one if `inside`; and whether
/// it runs all around. A seam that closes on itself (a box section, its corners rounded or sharp) is both:
/// the bead runs the whole ring (W118), or where `picked`, the points picked on the seam's edges,
/// name several, along those: one bead for each run of them (W119).
///
/// # Errors
/// [`MitreRefusal`].
pub fn mitre_weld(picks: [(&Body, usize); 2], face: MitreFace, inside: bool, picked: &[[f64; 3]]) -> Result<(Vec<Body>, MitreRun)> {
    laid(picks, face, seam_paths(picks, inside, picked)?)
}

/// [`mitre_weld`] on one side alone of a seam that runs on over sharp corners: the one nearest the first of `picked`,
/// else the outside or the inside corner. For a weld on a stretch of that side, beside a part standing on it.
///
/// # Errors
/// [`MitreRefusal`].
pub(crate) fn mitre_side(picks: [(&Body, usize); 2], face: MitreFace, inside: bool, picked: &[[f64; 3]]) -> Result<(Vec<Body>, MitreRun)> {
    let (paths, skins) = seam_paths(picks, inside, &[])?;
    if !paths.iter().any(|path| has_corner(path)) {
        return mitre_weld(picks, face, inside, picked);
    }
    let (a, fa) = picks[0];
    let edges = outline(cut_edges(a, fa, normal(a, fa).ok_or(MitreRefusal::NotMitre)?));
    let off = |e: &CutEdge, q: [f64; 3]| a.closest_to_point(&[], &[e.edge], q).ok().flatten().map_or(f64::INFINITY, |c| c.distance);
    let side = match picked.first() {
        Some(&q) => edges.iter().min_by(|x, y| off(x, q).total_cmp(&off(y, q))),
        None => seam_seed(&edges, inside),
    };
    let side = side.ok_or(MitreRefusal::NotMitre)?.pts.clone();
    // (with the round corners it runs on over)
    let ends = |run: &[[f64; 3]]| run.first().copied().zip(run.last().copied());
    let same =
        |run: &Vec<[f64; 3]>| ends(run).zip(ends(&side)).is_some_and(|((p, q), (r, s))| (near(p, r) && near(q, s)) || (near(p, s) && near(q, r)));
    let on = paths.iter().filter(|path| !sharp(path)).flat_map(|path| stretches(path)).find(|stretch| stretch.iter().any(same));
    laid(picks, face, (vec![on.unwrap_or_else(|| vec![side])], skins))
}

/// [`mitre_weld`]'s beads along the seams `paths`, `skins` the first part's beside them.
fn laid(picks: [(&Body, usize); 2], face: MitreFace, (paths, skins): (Vec<Path>, Vec<usize>)) -> Result<(Vec<Body>, MitreRun)> {
    let mut bodies = Vec::new();
    let mut height = f64::INFINITY;
    let mut uncut = None;
    // over sharp corners the straight beads are mitred into one solid (W118).
    // shortcut: where the kernel refuses that, each side has its own bead, and that is told; upgrade when it cuts it
    let mut seams = Vec::new();
    let mut apart = false;
    let mut round = true;
    for path in paths {
        if !has_corner(&path) {
            seams.push(path);
            continue;
        }
        let one = if sharp(&path) { cornered } else { patched };
        let whole = one(picks, face, &path, &skins).and_then(|(body, over, about)| {
            let (cut, left) = out_of(&body, picks)?;
            // (one that runs into a part holds more, and that is told)
            if left.is_none() {
                sound(&cut, about)?;
            }
            Ok(((cut, left), over))
        });
        match whole {
            Ok(((cut, left), over)) => {
                height = height.min(over);
                uncut = uncut.or(left);
                round &= ring(&path);
                bodies.push(cut);
            }
            Err(_) => {
                apart = true;
                round = false;
                seams.extend(if sharp(&path) { path.into_iter().map(|run| vec![run]).collect::<Vec<Path>>() } else { stretches(&path) });
            }
        }
    }
    let over_corners = !bodies.is_empty();
    for path in &seams {
        // (at a leaning rim the end section is read in the seam's middle, let out past the rim and cut off along it, W629)
        let mut drawn = rims::Drawn::of(picks, path);
        let mut read = sections_and_height(picks, face, &drawn.path, &skins, false);
        // (one side of a sharp box section ends at the outside corner so too, in a plane of each part)
        if matches!(read, Err(MitreRefusal::NoSkin { .. })) {
            drawn = rims::Drawn::at_corners(picks, path);
            read = sections_and_height(picks, face, &drawn.path, &skins, false);
        }
        let path = &drawn.path;
        let (mut sections, pieces, over) = read?;
        drawn.let_out(&mut sections);
        height = height.min(over);
        // edge by edge, joined; where the kernel will not join two pieces on their shared section
        // (Blended's cubic faces, sm13: "the union deleted face 5"; their cut pieces neither, SM14),
        // one loft through every station, graded along the straight edges
        let lofted = match joined(&sections, &pieces) {
            Ok(Some(body)) => vec![body],
            Ok(None) | Err(_) => {
                let (mut sections, pieces) = mitre_sections(picks, face, path, &skins, true)?;
                drawn.let_out(&mut sections);
                if ring(path) { ring_lofts(&sections, &pieces)? } else { vec![loft_regions(&sections)?] }
            }
        };
        for body in drawn.trimmed(lofted)? {
            // each part cut out of the bead where it dips in.
            // shortcut: a cut the kernel refuses (SMLib "no radial sector" on the inside seam's
            // lofted bead round a bend, F5) leaves the bead as lofted there, its dips into that
            // part kept, and told; upgrade when the kernel cuts it
            let (mut cut, mut left) = out_of(&body, picks)?;
            // (refused: one loft through the whole seam lies a hair otherwise along the parts' edges, W544; across a
            // gap the fill's underside runs along both parts' inner edges, round a bend too: clear of them, W672)
            if left.is_some() && !ring(path) && drawn.square() {
                let gap = mitre_gap(picks[0].0, picks[0].1, picks[1].0, picks[1].1).is_some_and(|gap| gap > TOUCH);
                let ways = if gap { &[(true, 0.0), (false, LIFTED), (true, LIFTED)][..] } else { &[(true, 0.0)] };
                let again = |&(graded, lift): &(bool, f64)| {
                    let (sections, pieces, _) = sections_lifted(picks, face, path, &skins, graded, lift).ok()?;
                    let one = if graded { loft_regions(&sections).ok()? } else { joined(&sections, &pieces).ok()?? };
                    out_of(&one, picks).ok().filter(|(_, left)| left.is_none())
                };
                if let Some((again, _)) = ways.iter().find_map(again) {
                    (cut, left) = (again, None);
                }
            }
            uncut = uncut.or(left);
            bodies.push(cut);
        }
    }
    let lower = match face {
        MitreFace::Convex { h, .. } | MitreFace::Blended { h, .. } if height < h - TOUCH => Some([h, height]),
        _ => None,
    };
    let run = match seams.as_slice() {
        [path] if !over_corners => Some(path.concat()).filter(|pts| is_straight(pts)).and_then(|pts| Some([*pts.first()?, *pts.last()?])),
        _ => None,
    };
    Ok((bodies, MitreRun { ring: round && seams.iter().all(|path| ring(path)), lower, uncut, run, apart }))
}

/// Whether `bead`, laid over sharp corners as one solid, is one: in one piece, and with a volume between `least` and `most`.
/// The kernel may cut coincident corners without a word and leave a side out, or keep what lay under it.
fn sound(bead: &Body, [least, most]: [f64; 2]) -> Result<()> {
    let (pieces, volume) = (bead.lumps().map_or(0, |lumps| lumps.len()), bead.volume_at(1e-9));
    if pieces == 1 && volume.is_some_and(|v| (least..=most).contains(&v)) {
        return Ok(());
    }
    Err(MitreRefusal::NothingLeft)
}

/// Whether the seam `path` runs straight from sharp corner to sharp corner, turning the same way at each.
fn sharp(path: &[Vec<[f64; 3]>]) -> bool {
    if path.len() < 2 || !path.iter().all(|run| is_straight(run)) {
        return false;
    }
    let ways: Vec<[f64; 3]> = path.iter().filter_map(|run| Some(unit(sub(*run.last()?, *run.first()?)))).collect();
    let mut turns: Vec<[f64; 3]> = ways.windows(2).map(|w| cross(w[0], w[1])).collect();
    if let (true, Some(&first), Some(&last)) = (ring(path), ways.first(), ways.last()) {
        turns.push(cross(last, first));
    }
    turns.iter().all(|&t| dot(t, t).sqrt() > OBLIQUE && dot(t, turns[0]) > 0.0)
}

/// One straight side of a seam that turns sharp corners: its bead's section, read in the side's middle, clear of them.
struct Side {
    /// The section's plane in the side's middle.
    plane: Plane,
    region: Region2,
    /// The way along the side, its middle, and half its length.
    way: [f64; 3],
    middle: [f64; 3],
    half: f64,
    /// How high its crest stands over its toes; infinite on a mark, which has none ([`section`]).
    over: f64,
    /// The section's lines from the first part's toe to the second's: its face, and its underside.
    above: Vec<Seg2>,
    under: Vec<Seg2>,
    toe: [f64; 2],
    foot: [f64; 2],
    /// The two skins past every side's toes, the first part's first.
    past: [[f64; 2]; 2],
    /// What the section holds with both parts cut out of it (mm²); `None` where the kernel would not cut one.
    area: Option<f64>,
}

impl Side {
    /// The side `run`; `k` tells it from its seam's others: no two end in one plane past their toes.
    fn read(picks: [(&Body, usize); 2], face: MitreFace, run: &[[f64; 3]], skins: &[usize], k: usize) -> Result<Side> {
        let gap = mitre_gap(picks[0].0, picks[0].1, picks[1].0, picks[1].1).ok_or(MitreRefusal::NotMitre)?;
        // a section's lines under its face: from the second part's toe over the underside to the first's ([`section`])
        let lines = if gap > TOUCH { 5 } else { 2 };
        let closing = |region: &Region2| -> Option<([f64; 2], [f64; 2], Vec<Seg2>, Vec<Seg2>)> {
            let segs = &region.outer.segs;
            let (over, under) = segs.split_at(segs.len().checked_sub(lines)?);
            let (Some(Seg2::Line { a, .. }), Some(Seg2::Line { b, .. })) = (under.first(), under.last()) else { return None };
            Some(([b.x, b.y], [a.x, a.y], over.to_vec(), under.to_vec()))
        };
        let (Some(&first), Some(&last)) = (run.first(), run.last()) else { return Err(MitreRefusal::SeamNotOneRun) };
        let (way, middle) = (unit(sub(last, first)), scale(add(first, last), 0.5));
        let half = dot(sub(last, first), way) / 2.0;
        let beside = [vec![sub(middle, scale(way, half.min(1.0) / 2.0)), add(middle, scale(way, half.min(1.0) / 2.0))]];
        let (sections, _, over) = sections_and_height(picks, face, &beside, skins, false)?;
        let (plane, region) = sections.into_iter().next().ok_or(MitreRefusal::SeamNotOneRun)?;
        let (toe, foot, above, under) = closing(&region).ok_or(MitreRefusal::SeamNotOneRun)?;
        // (the underside is drawn the other way, from the second part's toe to the first's)
        let under = under.into_iter().rev().map(|seg| if let Seg2::Line { a, b } = seg { Seg2::Line { a: b, b: a } } else { seg }).collect();
        let out = toe[0].abs().max(foot[0].abs()) + 1.0 + 0.25 * k as f64;
        let (wide, _) = mitre_sections(picks, MitreFace::Mark { w: Some(2.0 * out) }, &beside, skins, false)?;
        let (far_toe, far_foot, ..) = wide.first().and_then(|(_, region)| closing(region)).ok_or(MitreRefusal::SeamNotOneRun)?;
        let origin = add(arr(plane.origin), scale(way, dot(sub(middle, arr(plane.origin)), way)));
        let plane = Plane { origin: Vec3::new(origin[0], origin[1], origin[2]), ..plane };
        let mut side = Side { plane, region, way, middle, half, over, above, under, toe, foot, past: [far_toe, far_foot], area: None };
        let short = half.min(1.0) / 2.0;
        let (cut, left) = out_of(&side.laid(&side.region, -short, short)?, picks)?;
        side.area = cut.volume_at(1e-9).filter(|_| left.is_none()).map(|v| v / (2.0 * short));
        Ok(side)
    }

    /// The section's lines `segs` from toe to toe, closed `deep` below the seam on past every side's toes, there `sunk`
    /// under the skins or half as far again along them; above it for a `deep` below 0.
    fn closed(&self, segs: &[Seg2], sunk: bool, deep: f64) -> Region2 {
        let past = |near: [f64; 2], far: [f64; 2]| {
            if sunk { sub2(far, [0.0, DIP]) } else { add2(near, scale2(sub2(far, near), 1.5)) }
        };
        let (at_foot, at_toe) = (past(self.foot, self.past[1]), past(self.toe, self.past[0]));
        let pts = [self.foot, at_foot, [at_foot[0], -deep], [at_toe[0], -deep], at_toe, self.toe];
        let mut segs = segs.to_vec();
        segs.extend(pts.windows(2).map(|w| Seg2::Line { a: v2(w[0]), b: v2(w[1]) }));
        Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() }
    }

    /// `region`, drawn in the side's plane, along the side: `from` and `to` measured from its middle.
    fn laid(&self, region: &Region2, from: f64, to: f64) -> Result<Body> {
        let same = dot(cross(arr(self.plane.x), arr(self.plane.y)), self.way) > 0.0;
        let (start, end) = if same { (from, to) } else { (-to, -from) };
        Ok(extrude_planar_regions(&self.plane, std::slice::from_ref(region), start, end)?)
    }

    /// The most its section stands out from the seam or in under it.
    fn tall(&self) -> f64 {
        let ends = self.above.iter().chain(&self.under).filter_map(|seg| if let Seg2::Line { a, .. } = seg { Some(a.y.abs()) } else { None });
        let low = ends.fold(self.toe[1].abs().max(self.foot[1].abs()), f64::max);
        low + if self.over.is_finite() { self.over.max(0.0) } else { MARK_HEIGHT }
    }

    /// How much longer or shorter than its edge the corner to the side `next` makes a side, at a height of 1: the
    /// tangent of half the turn.
    fn turn(&self, next: &Side) -> f64 {
        let across = cross(self.way, next.way);
        dot(across, across).sqrt() / (1.0 + dot(self.way, next.way)).max(OBLIQUE)
    }

    /// What it holds along its own edge, and give or take how much with `turns` at its ends ([`Side::turn`]).
    fn holds(&self, turns: f64) -> [f64; 2] {
        // (the kernel would not cut a part out: the bead runs into it, and nothing is known of its volume)
        self.area.map_or([0.0, f64::INFINITY], |area| [area * 2.0 * self.half, area * turns * self.tall()])
    }
}

/// The bead along a [`sharp`] seam `path` as one solid, before the parts are cut out of it, the least its crest
/// stands over its toes, and the least and the most it holds with the parts cut out. What lies under every side's face,
/// each run on past its corners, less what lies under every side's underside: at a corner each side's bead so ends
/// where the next one's face cuts it, whatever their sections.
fn cornered(picks: [(&Body, usize); 2], face: MitreFace, path: &[Vec<[f64; 3]>], skins: &[usize]) -> Result<(Body, f64, [f64; 2])> {
    let sides = path.iter().enumerate().map(|(k, run)| Side::read(picks, face, run, skins, k)).collect::<Result<Vec<_>>>()?;
    let deep = 10.0 + sides.iter().map(|side| 2.0 * side.half).sum::<f64>();
    let closed = ring(path);
    let height = sides.iter().map(|side| side.over).fold(f64::INFINITY, f64::min);
    let mut solids: [Option<Body>; 2] = [None, None];
    let (mut volume, mut spare) = (0.0, 0.0);
    for (k, side) in sides.iter().enumerate() {
        let before = if k > 0 { sides.get(k - 1) } else { sides.last().filter(|_| closed) };
        let after = sides.get(k + 1).or_else(|| sides.first().filter(|_| closed));
        let [own, give] = side.holds(before.map_or(0.0, |b| b.turn(side)) + after.map_or(0.0, |next| side.turn(next)));
        volume += own;
        spare += give;
        // both run on along the skins, under them, past every side's toes: in the parts, and cut away with them.
        // The seam's own two ends stop as a straight seam's do ([`END_IN`])
        let on = side.half + deep;
        let start = if before.is_some() { -on } else { END_IN - side.half };
        let end = if after.is_some() { on } else { side.half - END_IN };
        let (full, hollow) = (side.closed(&side.above, true, deep), side.closed(&side.under, false, deep + 5.0));
        for (solid, region, start, end) in [(0, full, start, end), (1, hollow, -on, on)] {
            let laid = side.laid(&region, start, end)?;
            solids[solid] = Some(match solids[solid].take() {
                None => laid,
                Some(so_far) => boolean(&so_far, &laid, BoolOp::Intersect)?.ok_or(MitreRefusal::NothingLeft)?,
            });
        }
    }
    let [Some(full), Some(hollow)] = solids else { return Err(MitreRefusal::SeamNotOneRun) };
    let bead = boolean(&full, &hollow, BoolOp::Cut)?.ok_or(MitreRefusal::NothingLeft)?;
    // (a hundredth more for what the parts' own corners take; a side left out, or one not cut free, is far more)
    let spare = spare + 0.01 * volume;
    Ok((bead, height, [volume - spare, volume + spare]))
}

/// The way the seam edge `run` goes at its end, or at its start. (A curve's points give the ways halfway between them:
/// read on from the last two.)
fn end_way(run: &[[f64; 3]], at_end: bool) -> [f64; 3] {
    // (a seam cut back to its mate's end may name that point twice)
    let mut run = run.to_vec();
    run.dedup_by(|p, q| near(*p, *q));
    let n = run.len();
    if n < 3 || is_straight(&run) {
        return unit(sub(run[n - 1], run[0]));
    }
    let [p, q, r] = if at_end { [run[n - 1], run[n - 2], run[n - 3]] } else { [run[0], run[1], run[2]] };
    let way = sub(scale(unit(sub(p, q)), 1.5), scale(unit(sub(q, r)), 0.5));
    unit(if at_end { way } else { scale(way, -1.0) })
}

/// Whether the seam turns a sharp corner from its edge `one` to the edge `next`.
fn turns_sharp(one: &[[f64; 3]], next: &[[f64; 3]]) -> bool {
    let (p, q) = (end_way(one, true), end_way(next, false));
    let across = cross(p, q);
    dot(across, across).sqrt() > SHARP || dot(p, q) < 0.0
}

/// Whether the seam `path` turns a sharp corner anywhere.
fn has_corner(path: &[Vec<[f64; 3]>]) -> bool {
    sharp(path)
        || path.windows(2).any(|w| turns_sharp(&w[0], &w[1]))
        || (ring(path) && path.last().zip(path.first()).is_some_and(|(p, q)| turns_sharp(p, q)))
}

/// The seam `path` in the stretches between its sharp corners, a ring's from one on. A ring with one corner only is
/// parted in the middle of the straight edge behind it too: no stretch meets itself.
fn stretches(path: &[Vec<[f64; 3]>]) -> Vec<Path> {
    let mut runs = path.to_vec();
    let closed = ring(path);
    let last = runs.len().saturating_sub(1);
    if closed && let Some(k) = (0..runs.len()).find(|&k| turns_sharp(&runs[k.checked_sub(1).unwrap_or(last)], &runs[k])) {
        runs.rotate_left(k);
    }
    let mut out: Vec<Path> = Vec::new();
    for run in runs {
        match out.last_mut() {
            Some(stretch) if !stretch.last().is_some_and(|one| turns_sharp(one, &run)) => stretch.push(run),
            _ => out.push(vec![run]),
        }
    }
    if closed
        && let [one] = out.as_mut_slice()
        && has_corner(one)
        && let Some(first) = one.first().filter(|run| is_straight(run)).cloned()
    {
        let (from, to) = (first[0], first[first.len() - 1]);
        let middle = scale(add(from, to), 0.5);
        one[0] = vec![middle, to];
        return vec![vec![vec![from, middle]], one.clone()];
    }
    out
}

/// [`cornered`] for a seam that turns some of its corners sharp and others round, or not all one way (an L-shaped
/// hollow section's): the bead of each of its [`stretches`], run on past its sharp ends and cut there. At a corner
/// turning down the side before it ends where the next one's face cuts it and the next starts under the side before; at one
/// turning up into the other side the one before ends at the next one's underside and the next starts on its face. So no
/// two of them share metal, and one solid is made of them.
/// shortcut: an edge that runs curved into a sharp corner is refused, each stretch has its own bead then, and that is
/// told; upgrade when a section with one turns up.
fn patched(picks: [(&Body, usize); 2], face: MitreFace, path: &[Vec<[f64; 3]>], skins: &[usize]) -> Result<(Body, f64, [f64; 2])> {
    let closed = ring(path);
    let parts = stretches(path);
    let mut count = 0;
    let mut read = |run: &Vec<[f64; 3]>| {
        count += 1;
        is_straight(run).then(|| Side::read(picks, face, run, skins, count)).transpose()
    };
    let sides = parts.iter().map(|part| part.iter().map(&mut read).collect::<Result<Vec<_>>>()).collect::<Result<Vec<_>>>()?;
    let side_at = |part: usize, last: bool| {
        let of = sides.get(part)?;
        if last { of.last()?.as_ref() } else { of.first()?.as_ref() }
    };
    let mut height = f64::INFINITY;
    let (mut volume, mut spare) = (0.0, 0.0);
    let mut bead: Option<Body> = None;
    for (k, part) in parts.iter().enumerate() {
        // the stretches it meets, and whether at a sharp corner
        let before = if k > 0 { Some(k - 1) } else { closed.then(|| parts.len() - 1) };
        let after = if k + 1 < parts.len() { Some(k + 1) } else { closed.then_some(0) };
        let (Some(first), Some(last)) = (part.first(), part.last()) else { return Err(MitreRefusal::SeamNotOneRun) };
        let corner = |other: Option<usize>, at_end: bool| -> Result<Option<(&Side, &Side)>> {
            let Some(other) = other else { return Ok(None) };
            let sharp = if at_end { turns_sharp(last, &parts[other][0]) } else { turns_sharp(&parts[other][parts[other].len() - 1], first) };
            if !sharp {
                return Ok(None);
            }
            side_at(k, at_end).zip(side_at(other, !at_end)).map(Some).ok_or(MitreRefusal::SeamNotOneRun)
        };
        let ends = [corner(before, false)?, corner(after, true)?];
        // how far past each end it runs: past a sharp corner through the other side's face and underside, up to where the
        // seam goes on smoothly, or short of the seam's own end
        let on = [(before, ends[0]), (after, ends[1])].map(|(other, corner)| match corner {
            Some((own, next)) => past_corner(own, next)[0],
            None if other.is_some() => 0.0,
            None => -END_IN,
        });
        let mut body = match (part.as_slice(), side_at(k, false)) {
            ([_], Some(side)) => {
                height = height.min(side.over);
                side.laid(&side.region, -side.half - on[0], side.half + on[1])?
            }
            _ => {
                let mut mid = part.clone();
                let n = mid.len();
                if let Some((own, _)) = ends[0] {
                    mid[0] = vec![own.middle, last_of(first)?];
                }
                if let Some((own, _)) = ends[1] {
                    mid[n - 1] = vec![last[0], own.middle];
                }
                // from the middle of its side a sharp end's section is run on as it is
                let more = [0, 1].map(|e| ends[e].map_or(on[e], |(own, _)| own.half + on[e]));
                let (body, over) = run_on(picks, face, &mid, skins, more)?;
                height = height.min(over);
                body
            }
        };
        for (e, corner) in ends.into_iter().enumerate() {
            let Some((own, other)) = corner else { continue };
            let tool = corner_tool(own, other, e == 1)?;
            body = boolean(&body, &tool, BoolOp::Cut)?.ok_or(MitreRefusal::NothingLeft)?;
        }
        for (j, run) in part.iter().enumerate() {
            if let Some(side) = &sides[k][j] {
                let turn = |corner: Option<(&Side, &Side)>, here: bool| corner.filter(|_| here).map_or(0.0, |(own, other)| own.turn(other));
                let [own, give] = side.holds(turn(ends[0], j == 0) + turn(ends[1], j + 1 == part.len()));
                volume += own;
                spare += give;
                continue;
            }
            // (round a bend the section goes over from one side's to the next one's: about their mean, give or take half)
            let beside: Vec<&Side> = [j.checked_sub(1), Some(j + 1)].into_iter().flatten().filter_map(|i| sides[k].get(i)?.as_ref()).collect();
            let long: f64 = run.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum();
            let most = beside.iter().map(|side| side.area.unwrap_or(f64::INFINITY)).fold(0.0, f64::max);
            let tall = beside.iter().map(|side| side.tall()).fold(0.0, f64::max);
            if beside.is_empty() || !most.is_finite() {
                spare = f64::INFINITY;
                continue;
            }
            volume += most * long;
            spare += most * (long / 2.0 + std::f64::consts::PI * tall);
        }
        bead = Some(match bead {
            None => body,
            Some(so_far) => boolean(&so_far, &body, BoolOp::Union)?.ok_or(MitreRefusal::NothingLeft)?,
        });
    }
    let spare = spare + 0.01 * volume;
    Ok((bead.ok_or(MitreRefusal::SeamNotOneRun)?, height, [volume - spare, volume + spare]))
}

/// The last of a seam edge's points.
fn last_of(run: &[[f64; 3]]) -> Result<[f64; 3]> {
    run.last().copied().ok_or(MitreRefusal::SeamNotOneRun)
}

/// The bead along the smooth stretch `path`, its two end sections run on as they are by `more`; and the least its crest
/// stands over its toes. Edge by edge, else one graded loft, as [`laid`] does.
fn run_on(picks: [(&Body, usize); 2], face: MitreFace, path: &[Vec<[f64; 3]>], skins: &[usize], more: [f64; 2]) -> Result<(Body, f64)> {
    let lengthened = |graded: bool| -> Result<(Vec<(Plane, Region2)>, Vec<usize>, f64)> {
        let (mut sections, mut pieces, over) = sections_and_height(picks, face, path, skins, graded)?;
        for (e, more) in more.into_iter().enumerate() {
            // (the end stations lie [`END_IN`] in)
            let far = more + END_IN;
            let run = if e == 0 { path.first() } else { path.last() }.ok_or(MitreRefusal::SeamNotOneRun)?;
            let way = if e == 0 { scale(end_way(run, false), -1.0) } else { end_way(run, true) };
            let at = if e == 0 { 0 } else { sections.len().saturating_sub(1) };
            let (plane, region) = sections.get(at).cloned().ok_or(MitreRefusal::SeamNotOneRun)?;
            let moved = |by: f64| {
                let o = add(arr(plane.origin), scale(way, by));
                (Plane { origin: Vec3::new(o[0], o[1], o[2]), ..plane }, region.clone())
            };
            // up to an end short by, the section itself moves: no sliver of its own
            if more <= 0.0 {
                sections[at] = moved(far);
                continue;
            }
            let mut steps = Vec::new();
            let mut step = GRADE_FIRST;
            while graded && 2.0 * step < far {
                steps.push(step);
                step *= 2.0;
            }
            steps.push(far);
            let added = steps.len();
            for by in steps {
                if e == 0 { sections.insert(0, moved(by)) } else { sections.push(moved(by)) }
            }
            if e == 0 {
                pieces.iter_mut().for_each(|p| *p += added);
                pieces.insert(0, 0);
            } else {
                pieces.push(sections.len() - 1);
            }
        }
        Ok((sections, pieces, over))
    };
    let (sections, pieces, over) = lengthened(false)?;
    if let Ok(Some(body)) = joined(&sections, &pieces) {
        return Ok((body, over));
    }
    let (sections, ..) = lengthened(true)?;
    Ok((loft_regions(&sections)?, over))
}

/// At the sharp corner between the side `own` and the side `other`: how far `own`'s bead runs on past it, and how far
/// along `other`, from the corner over that side and away from it, what cuts it there has to reach.
fn past_corner(own: &Side, other: &Side) -> [f64; 3] {
    let across = cross(own.way, other.way);
    let tall = own.tall().max(other.tall());
    let on = 1.0 + 2.0 * tall / dot(across, across).sqrt().max(SHARP);
    [on, tall + 1.0 + on * dot(own.way, other.way).max(0.0), on + tall + 1.0]
}

/// What the bead on the side `own` loses at its sharp corner with the side `other`, `own` the one before the corner
/// (`at_end`) or after it ([`patched`]).
fn corner_tool(own: &Side, other: &Side, at_end: bool) -> Result<Body> {
    let [_, over, away] = past_corner(own, other);
    // whether the seam turns down there, away from the way out of the side before the corner
    let (first, next) = if at_end { (own, other) } else { (other, own) };
    let down = dot(next.way, arr(first.plane.y)) < 0.0;
    // clear of where the skins stand past the toes
    let deep = away + 1.5 * other.past[0][1].abs().max(other.past[1][1].abs());
    let region = match (at_end, down) {
        (true, true) => other.closed(&other.above, true, -deep),
        (true, false) => other.closed(&other.under, false, deep),
        (false, true) => other.closed(&other.under, false, -deep),
        (false, false) => other.closed(&other.above, true, deep),
    };
    // the corner is where `other` starts, or where it ends
    let (from, to) = if at_end { (-other.half - away, -other.half + over) } else { (other.half - over, other.half + away) };
    other.laid(&region, from, to)
}

/// On a seam that closes over sharp corners ([`sharp_ring`]) the middle of the side of it farthest across from the one
/// nearest `q`: where the other side of a weld on one stretch of it lies.
pub(crate) fn side_across(a: &Body, fa: usize, q: [f64; 3]) -> Option<[f64; 3]> {
    let edges = outline(cut_edges(a, fa, normal(a, fa)?));
    let (path, _) = seam_from(a, &edges, false).filter(|(path, _)| ring(path) && has_corner(path))?;
    let straight: Vec<([f64; 3], [f64; 3])> =
        path.iter().filter(|run| is_straight(run)).filter_map(|run| Some((*run.first()?, *run.last()?))).collect();
    // square to the side, from its line
    let off = |&(p, r): &([f64; 3], [f64; 3]), q: [f64; 3]| {
        let (d, way) = (sub(q, p), unit(sub(r, p)));
        let on = dot(d, way);
        let side = sub(d, scale(way, on));
        (dot(side, side).sqrt(), on - on.clamp(0.0, dot(sub(r, p), way)))
    };
    let near = straight.iter().min_by(|x, y| {
        let [x, y] = [off(x, q), off(y, q)].map(|(side, past)| side.det_hypot(past));
        x.total_cmp(&y)
    })?;
    let way = unit(sub(near.1, near.0));
    let along = |s: &&([f64; 3], [f64; 3])| {
        let turn = cross(way, unit(sub(s.1, s.0)));
        dot(turn, turn).sqrt() < OBLIQUE
    };
    let middle = |s: &([f64; 3], [f64; 3])| scale(add(s.0, s.1), 0.5);
    let far = straight.iter().filter(along).max_by(|x, y| off(near, middle(x)).0.total_cmp(&off(near, middle(y)).0))?;
    (off(near, middle(far)).0 > TOUCH).then(|| middle(far))
}

/// `body` with both parts cut out of it, the second one first where the kernel refuses a cut the other way;
/// and the part it would cut out in neither order.
fn out_of(body: &Body, [(a, _), (b, _)]: [(&Body, usize); 2]) -> Result<(Body, Option<&'static str>)> {
    let cut = |order: [(&Body, &'static str); 2]| -> Result<(Body, Option<&'static str>)> {
        let (mut rest, mut uncut) = (body.clone(), None);
        for (part, name) in order {
            match boolean(&rest, part, BoolOp::Cut) {
                Ok(Some(cut)) => rest = cut,
                Ok(None) => return Err(MitreRefusal::NothingLeft),
                Err(_) => uncut = Some(name),
            }
        }
        Ok((rest, uncut))
    };
    let first = cut([(a, "Left"), (b, "Right")])?;
    if first.1.is_none() {
        return Ok(first);
    }
    Ok(cut([(b, "Right"), (a, "Left")]).ok().filter(|(_, uncut)| uncut.is_none()).unwrap_or(first))
}

/// A ring's graded `sections` in lofts from seam edge to seam edge (`pieces`: where each starts),
/// two at least and none past [`LOFT_SECTIONS`], joined.
/// shortcut: lofts the kernel will not join stay apart, each a body, as an edge weld's runs do;
/// upgrade when it joins cubic faces on a shared section.
fn ring_lofts(sections: &[(Plane, Region2)], pieces: &[usize]) -> Result<Vec<Body>> {
    let mut lofts = Vec::new();
    let mut from = 0;
    for k in 1..pieces.len() {
        if k == pieces.len() / 2 || pieces.get(k + 1).is_none_or(|&next| next - pieces[from] >= LOFT_SECTIONS) {
            lofts.push(loft_regions(&sections[pieces[from]..=pieces[k]])?);
            from = k;
        }
    }
    let one = union_all(&lofts.iter().collect::<Vec<_>>());
    Ok(one.map_or(lofts, |body| vec![body]))
}

/// The seam [`mitre_weld`] lays its bead along, one path, or one for each run of the edges
/// `picked` on a ring; and the first part's skins beside it.
fn seam_paths([(a, fa), (b, fb)]: [(&Body, usize); 2], inside: bool, picked: &[[f64; 3]]) -> Result<(Vec<Path>, Vec<usize>)> {
    let gap = mitre_gap(a, fa, b, fb).ok_or(MitreRefusal::NotMitre)?;
    let n = normal(a, fa).ok_or(MitreRefusal::NotMitre)?;
    let edges = outline(cut_edges(a, fa, n));
    let seed = seam_seed(&edges, inside).ok_or(MitreRefusal::NotMitre)?;
    let (path, skins) = path_beside(a, &edges, seed.skin)?;
    if ring(&path) {
        // the edge of it nearest each pick, on either part's side of the gap
        let off = |e: &CutEdge, q: [f64; 3]| a.closest_to_point(&[], &[e.edge], q).ok().flatten().map(|c| c.distance);
        let nearest = |q: [f64; 3]| {
            let found = edges.iter().filter_map(|e| Some((off(e, q)?, e.edge))).min_by(|x, y| x.0.total_cmp(&y.0));
            found.filter(|&(d, _)| d <= gap + TOUCH).map(|(_, edge)| edge)
        };
        let held: Vec<usize> = picked.iter().filter_map(|&q| nearest(q)).collect();
        // and the round between two edges picked: one bead along all three
        let ends = |e: &CutEdge| [e.pts[0], e.pts[e.pts.len() - 1]];
        let meets =
            |e: &CutEdge, p: [f64; 3]| edges.iter().any(|o| o.edge != e.edge && held.contains(&o.edge) && ends(o).iter().any(|&q| near(p, q)));
        let between = |e: &CutEdge| {
            let [p, q] = ends(e);
            let chord = sub(q, p);
            length(e) > dot(chord, chord).sqrt() + STRAIGHT && meets(e, p) && meets(e, q)
        };
        let taken: Vec<usize> = edges.iter().filter(|e| held.contains(&e.edge) || between(e)).map(|e| e.edge).collect();
        let named: Vec<CutEdge> = edges.into_iter().filter(|e| taken.contains(&e.edge)).collect();
        if named.len() > 1 {
            let paths = grouped(named).into_iter().map(|run| chained(run.into_iter().map(|e| e.pts).collect())).collect::<Result<_>>()?;
            return Ok((paths, skins));
        }
    }
    // no farther than the second part's seam goes (B4-11: its flange the narrower)
    let mate = normal(b, fb).and_then(|nb| seam_from(b, &outline(cut_edges(b, fb, nb)), inside));
    let path = match mate {
        Some((mate, _)) if !ring(&path) => {
            let across = scale(n, -gap);
            cut_back(path, &mate.iter().map(|run| run.iter().map(|&q| add(q, across)).collect()).collect::<Vec<_>>())
        }
        _ => path,
    };
    Ok((vec![path], skins))
}

/// The straight stretches of the seam [`mitre_weld`] lays its bead along, across a gap in its middle, each with the unit
/// way out between the two parts' skins beside it. `None` where no seam is read.
pub(crate) fn straight_seams(picks: [(&Body, usize); 2], inside: bool) -> Option<Vec<([[f64; 3]; 2], [f64; 3])>> {
    let [(a, fa), (b, fb)] = picks;
    let into = scale(normal(a, fa)?, mitre_gap(a, fa, b, fb)?);
    let edges = [outline(cut_edges(a, fa, normal(a, fa)?)), outline(cut_edges(b, fb, normal(b, fb)?))];
    let skin = |body: &Body, edges: &[CutEdge], p: [f64; 3]| {
        let near = edges.iter().filter_map(|e| Some((body.closest_to_point(&[], &[e.edge], p).ok().flatten()?, e.skin)));
        let (near, skin) = near.min_by(|x, y| x.0.distance.total_cmp(&y.0.distance))?;
        body.face_normal_at(skin, near.to.into()).ok().flatten().map(arr)
    };
    let (paths, _) = seam_paths(picks, inside, &[]).ok()?;
    let straight = paths.iter().flatten().filter(|pts| is_straight(pts)).filter_map(|pts| {
        let ends = [*pts.first()?, *pts.last()?];
        let middle = scale(add(ends[0], ends[1]), 0.5);
        let out = unit(add(skin(a, &edges[0], middle)?, skin(b, &edges[1], add(middle, into))?));
        Some((ends.map(|end| add(end, scale(into, 0.5))), out))
    });
    Some(straight.collect())
}

/// `path` without what runs on past an end of the seam `mate`, which lies along it.
fn cut_back(mut path: Path, mate: &[Vec<[f64; 3]>]) -> Path {
    let place = |runs: &[Vec<[f64; 3]>], q: [f64; 3]| runs.iter().enumerate().find_map(|(r, run)| on_run(run, q).map(|(k, s)| (r, k, s)));
    let stops: Vec<[f64; 3]> = mate.first().and_then(|run| run.first()).into_iter().chain(mate.last().and_then(|run| run.last())).copied().collect();
    // its last end, then turned round the other
    for _ in 0..2 {
        let ends = path.first().and_then(|run| run.first()).zip(path.last().and_then(|run| run.last()));
        let Some((&first, &last)) = ends else { return path };
        if place(mate, last).is_none() {
            let on = stops.iter().filter(|&&q| !near(q, first)).filter_map(|&q| Some((place(&path, q)?, q)));
            let stop = on.max_by(|((r, k, s), _), ((r2, k2, s2), _)| (r, k).cmp(&(r2, k2)).then(s.total_cmp(s2)));
            if let Some(((r, k, _), q)) = stop {
                path.truncate(r + 1);
                path[r].truncate(k + 1);
                path[r].push(q);
            }
        }
        path.reverse();
        for run in &mut path {
            run.reverse();
        }
    }
    path
}

/// The piece of `run`, a seam edge's points, that `q` lies on, and how far along that piece (0 to 1).
fn on_run(run: &[[f64; 3]], q: [f64; 3]) -> Option<(usize, f64)> {
    run.windows(2).enumerate().find_map(|(k, w)| {
        let d = sub(w[1], w[0]);
        let long = dot(d, d);
        let s = if long > 0.0 { (dot(sub(q, w[0]), d) / long).clamp(0.0, 1.0) } else { 0.0 };
        near(add(w[0], scale(d, s)), q).then_some((k, s))
    })
}

/// [`mitre_weld`]'s sections along `path` (`skins`: the first part's beside it), station by
/// station, and where each seam edge starts; `graded` as [`stations`] takes it.
fn mitre_sections(
    picks: [(&Body, usize); 2],
    face: MitreFace,
    path: &[Vec<[f64; 3]>],
    skins: &[usize],
    graded: bool,
) -> Result<(Vec<(Plane, Region2)>, Vec<usize>)> {
    sections_and_height(picks, face, path, skins, graded).map(|(sections, pieces, _)| (sections, pieces))
}

/// [`mitre_sections`], and the least any section's crest stands over its toes.
fn sections_and_height(
    picks: [(&Body, usize); 2],
    face: MitreFace,
    path: &[Vec<[f64; 3]>],
    skins: &[usize],
    graded: bool,
) -> Result<(Vec<(Plane, Region2)>, Vec<usize>, f64)> {
    sections_lifted(picks, face, path, skins, graded, 0.0)
}

/// [`sections_and_height`], the fill of a gap `lift` short of the inner skins.
fn sections_lifted(
    [(a, fa), (b, fb)]: [(&Body, usize); 2],
    face: MitreFace,
    path: &[Vec<[f64; 3]>],
    skins: &[usize],
    graded: bool,
    lift: f64,
) -> Result<(Vec<(Plane, Region2)>, Vec<usize>, f64)> {
    let gap = mitre_gap(a, fa, b, fb).ok_or(MitreRefusal::NotMitre)?;
    // each part's cut edge, this far from the gap's middle (the mitre plane)
    let e = if gap > TOUCH { gap / 2.0 } else { 0.0 };
    let m = scale(normal(a, fa).ok_or(MitreRefusal::NotMitre)?, -1.0);
    // across a gap each toe lies its half of the width out from its own part's edge
    let half = e + match face {
        MitreFace::Mark { w } => w.unwrap_or_else(|| mark_width(thinner((a, skins), (b, fb), path).unwrap_or(MITRE_TOES / 2.0))) / 2.0,
        MitreFace::Convex { w, .. } => w / 2.0,
        MitreFace::Blended { w, o, .. } => w / 2.0 + o,
    };
    // shortcut: across a gap, and under a higher face, the toes on a bend still taper the straight edge beside it; part that
    // too when it shows
    let mark = matches!(face, MitreFace::Mark { .. }) && !graded && e == 0.0 && path.len() > 1;
    let parted = mark.then(|| off_the_bends([(a, fa), (b, fb)], path, skins, half));
    let path = parted.as_deref().unwrap_or(path);
    let (along, pieces) = stations(path, m, graded);
    let reach = 4.0 * (half + MARK_HEIGHT + 1.0)
        + match face {
            MitreFace::Mark { .. } => 0.0,
            MitreFace::Convex { h, .. } | MitreFace::Blended { h, .. } => 4.0 * h,
        };
    let mut sections = Vec::with_capacity(along.len());
    let mut height = f64::INFINITY;
    for (k, &(seam, t)) in along.iter().enumerate() {
        // the first part's seam, moved to the gap's middle
        let p = sub(seam, scale(m, e));
        let mut u = unit(cross(t, m));
        // (just inside each part's cut face: in the gap itself neither part is met, and the bead lay
        // the wrong way out or not by which part was picked first, B4-3 to B4-5)
        let probe = |at: f64| add(add(p, scale(m, at)), scale(u, 0.05));
        if a.contains(probe(e + TOUCH).into()) || b.contains(probe(-(e + TOUCH)).into()) {
            u = scale(u, -1.0);
        }
        let skin = |at: f64| -> Result<Skin> {
            let (part, name) = if at > 0.0 { (a, "Left") } else { (b, "Right") };
            let missing = MitreRefusal::NoSkin { part: name, a: at.abs(), at: p };
            let from = add(add(p, scale(m, at)), scale(u, reach));
            let down = scale(u, -1.0);
            let (d, f) = part.raycast_face(from.into(), down.into()).ok_or_else(|| missing.clone())?;
            let q = add(from, scale(down, d));
            let nq = part.face_normal_at(f, q.into()).ok().flatten().map(arr).ok_or(missing)?;
            Ok(Skin { q: [at, dot(sub(q, p), u)], n: [dot(nq, m), dot(nq, u)] })
        };
        // how far along the seam from here the straight edges ending here have their middles
        let middles = path.iter().zip(pieces.windows(2)).filter(|(pts, w)| is_straight(pts) && w[0] <= k && k <= w[1]);
        let feet: Vec<f64> = middles.map(|(pts, _)| dot(sub(scale(add(pts[0], pts[pts.len() - 1]), 0.5), seam), t)).chain([0.0]).collect();
        // across a gap: where each part's inner skin is, beside its cut edge (the ray leaving it).
        // The shallower of here and the edge's middle: a sharp box section's corner ends in the
        // walls square to it, where the ray runs on through them across the whole tube (B23-3)
        let inner = |at: f64| -> Result<[f64; 2]> {
            let part = if at > 0.0 { a } else { b };
            let mut found: Option<f64> = None;
            for &foot in &feet {
                let from = add(add(add(p, scale(t, foot)), scale(m, at)), scale(u, reach));
                let hits = part.face_hits_by_ray(from, scale(u, -1.0))?;
                // (where a bend ends the ray runs through the edge there and meets the outer skin twice, once on each
                // face: the section was closed at the outer skin, the gap left open, and no part could be cut out, W786)
                let outer = hits.first().map_or(0.0, |hit| hit.distance);
                if let Some(out) = hits.iter().find(|hit| hit.distance > outer + TOUCH) {
                    let depth = dot(sub(out.point, p), u);
                    found = Some(found.map_or(depth, |f| f.max(depth)));
                }
            }
            let depth = found.ok_or(MitreRefusal::NoSkin { part: if at > 0.0 { "Left" } else { "Right" }, a: at.abs(), at: p })?;
            Ok([at, depth])
        };
        let bottom = if e > 0.0 {
            let eps = 0.01_f64.min(half / 4.0);
            let (ia, ib) = (inner(e + eps)?, inner(-(e + eps))?);
            // and DIP into each part, where its skin may slope: over that skin, not the edge's height
            // (inside a 60° corner the edge's lay outside the part and left a sliver along it)
            let (da, db) = (inner(e + DIP)?, inner(-(e + DIP))?);
            // into each part by DIP, its inner seam, across the gap flush with the inner skins
            [[-e - DIP, db[1] + DIP], [-e, ib[1]], [e, ia[1]], [e + DIP, da[1] + DIP]].map(|[at, depth]| [at, depth + lift]).to_vec()
        } else {
            Vec::new()
        };
        // how far out this section's plane meets its neighbours' (round an inside bend, the hub)
        let room = [k.checked_sub(1), k.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|j| along.get(j))
            .map(|&(q, s)| dot(sub(q, seam), s) / dot(u, s))
            .filter(|&d| d > 0.0)
            .fold(f64::INFINITY, f64::min);
        let (segs, over) = section(face, half, e, &bottom, room, &skin)?;
        height = height.min(over);
        sections.push((
            Plane { origin: Vec3::new(p[0], p[1], p[2]), x: Vec3::new(m[0], m[1], m[2]), y: Vec3::new(u[0], u[1], u[2]) },
            Region2 { outer: Loop2 { segs }, holes: Vec::new() },
        ));
    }
    Ok((sections, pieces, height))
}

/// `path` with its straight edges parted where the toes of a mark, `half` to each side, come off the bend beside them: at the
/// edge's own end one of them lies down on the round, and a mark drawn from there to the far end slopes into the part all along.
fn off_the_bends(picks: [(&Body, usize); 2], path: &[Vec<[f64; 3]>], skins: &[usize], half: f64) -> Path {
    let (closed, end) = (ring(path), path.len().saturating_sub(1));
    let bend = |k: Option<usize>| k.and_then(|k| path.get(k)).is_some_and(|run| !is_straight(run));
    let mut out = Path::new();
    for (k, run) in path.iter().enumerate() {
        let before = if k > 0 { Some(k - 1) } else { closed.then_some(end) };
        let after = if k < end { Some(k + 1) } else { closed.then_some(0) };
        let (true, Some(&first), Some(&last)) = (is_straight(run) && (bend(before) || bend(after)), run.first(), run.last()) else {
            out.push(run.clone());
            continue;
        };
        let (chord, step) = (sub(last, first), 2.0 * END_IN);
        let (way, long) = (unit(chord), dot(chord, chord).sqrt());
        let at = |d: f64| add(first, scale(way, d));
        // the corners of the mark's section there
        let read = |d: f64| -> Option<Vec<Vec2>> {
            let here = [vec![at(d - step), at(d + step)]];
            let (sections, ..) = sections_and_height(picks, MitreFace::Mark { w: Some(2.0 * half) }, &here, skins, false).ok()?;
            Some(sections.first()?.1.outer.segs.iter().map(|seg| crate::weld_groove::ends(seg).0).collect())
        };
        let middle = read(long / 2.0);
        let clear = |far: bool| -> Option<f64> {
            let alike = |d: f64| {
                let same = |x: &[Vec2], y: &[Vec2]| x.iter().zip(y).all(|(p, q)| cad_geom::section_points::square_gap(*p, *q) <= END_IN);
                read(if far { long - d } else { d }).zip(middle.as_ref()).is_some_and(|(x, y)| x.len() == y.len() && same(&x, y))
            };
            if alike(step) { None } else { [1.0, 2.0, 4.0].map(|k| k * half).into_iter().find(|&d| 2.0 * d < long && alike(d)) }
        };
        let from = if bend(before) { clear(false) } else { None };
        let to = if bend(after) { clear(true) } else { None };
        let places: Vec<[f64; 3]> = [Some(first), from.map(at), to.map(|d| at(long - d)), Some(last)].into_iter().flatten().collect();
        out.extend(places.windows(2).map(<[_]>::to_vec));
    }
    out
}

/// The lofts through `sections` from each of `pieces` to the next (a seam edge each), joined into
/// one; `None` where a join leaves nothing.
fn joined(sections: &[(Plane, Region2)], pieces: &[usize]) -> Result<Option<Body>> {
    let mut body: Option<Body> = None;
    for w in pieces.windows(2) {
        let piece = loft_regions(&sections[w[0]..=w[1]])?;
        body = match body {
            None => Some(piece),
            Some(so_far) => match boolean(&so_far, &piece, BoolOp::Union)? {
                Some(one) => Some(one),
                None => return Ok(None),
            },
        };
    }
    Ok(body)
}

/// One edge of a part's cut face: its index, its other face, its points, and the cosine between
/// that face's normal (at the edge's middle) and the cut's: below 0 where the part comes to a
/// sharp edge.
struct CutEdge {
    edge: usize,
    skin: usize,
    pts: Vec<[f64; 3]>,
    lean: f64,
    /// An outer edge of a hollow section's cut ([`outline`]).
    hollow: bool,
}

/// Face `f`'s edges on `body`, `n` its normal.
fn cut_edges(body: &Body, f: usize, n: [f64; 3]) -> Vec<CutEdge> {
    body.edge_faces_and_points()
        .into_iter()
        .enumerate()
        .filter_map(|(edge, (faces, pts))| {
            if !faces.iter().any(|&g| g as usize == f) {
                return None;
            }
            let skin = faces.iter().map(|&g| g as usize).find(|&g| g != f)?;
            let pts: Vec<[f64; 3]> = pts.into_iter().map(arr).collect();
            let mid = *pts.get(pts.len() / 2)?;
            let m = body.face_normal_at(skin, mid.into()).ok().flatten()?;
            Some(CutEdge { edge, skin, lean: dot(arr(m), n), pts, hollow: false })
        })
        .collect()
}

/// Of the cut's `edges` one of the outside seam's, or of the inside one's.
fn seam_seed(edges: &[CutEdge], inside: bool) -> Option<&CutEdge> {
    let lean = |e: &CutEdge| if inside { -e.lean } else { e.lean };
    // of skins leaning alike (an angle's upright inner face and its bottom's free end both face
    // the same way, F5), the longest edge: the end's edge runs only the sheet's thickness, and
    // the kernel's edge order, which changes run to run, picked either.
    // shortcut: the longest of tied edges is the seam's, wrong where a part's end is longer than
    // its seam skin; upgrade to the longest tangent chain if such a mitre turns up
    edges.iter().filter(|e| lean(e) < -OBLIQUE).min_by(|x, y| {
        let d = lean(x) - lean(y);
        if d.abs() > 1e-9 { d.total_cmp(&0.0) } else { length(y).total_cmp(&length(x)) }
    })
}

/// How long edge `e` is.
fn length(e: &CutEdge) -> f64 {
    e.pts.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum()
}

/// `edges` in groups, each the edges that meet end to end.
fn grouped(mut edges: Vec<CutEdge>) -> Vec<Vec<CutEdge>> {
    let ends = |e: &CutEdge| [e.pts[0], e.pts[e.pts.len() - 1]];
    let mut groups = Vec::new();
    while let Some(first) = edges.pop() {
        let mut group = vec![first];
        let mut k = 0;
        while k < group.len() {
            let at = ends(&group[k]);
            let (on, off): (Vec<_>, Vec<_>) = edges.into_iter().partition(|e| ends(e).iter().any(|&p| at.iter().any(|&q| near(p, q))));
            group.extend(on);
            edges = off;
            k += 1;
        }
        groups.push(group);
    }
    groups
}

/// The cut face's outer edges, without a hollow section's bore: the longest loop. The bore's
/// edges lean as the skin's do and its flats are as long, so the seam could be read inside it.
fn outline(edges: Vec<CutEdge>) -> Vec<CutEdge> {
    let round = |group: &Vec<CutEdge>| group.iter().map(length).sum::<f64>();
    let loops = grouped(edges);
    let hollow = loops.len() > 1;
    let mut outer = loops.into_iter().max_by(|x, y| round(x).total_cmp(&round(y))).unwrap_or_default();
    outer.iter_mut().for_each(|e| e.hollow = hollow);
    outer.sort_by_key(|e| e.edge);
    outer
}

/// The seam along the cut's `edges` beside `skin` of `a` and the skins it runs on into, and those
/// skins. A hollow section's runs on over its sharp corners too, all the way round (W118); a solid bar's stops there.
fn path_beside(a: &Body, edges: &[CutEdge], skin: usize) -> Result<(Path, Vec<usize>)> {
    if edges.iter().any(|e| e.skin == skin) && edges.iter().all(|e| e.hollow) {
        let path = chained(edges.iter().map(|e| e.pts.clone()).collect())?;
        if ring(&path) && has_corner(&path) {
            return Ok((path, edges.iter().map(|e| e.skin).collect()));
        }
    }
    let skins = solidcraft_kernel::tangent_face_chain_of_faces(a, &[skin], solidcraft_geom::TANGENT_CHAIN)?;
    let runs = edges.iter().filter(|e| e.skin == skin || skins.contains(&e.skin)).map(|e| e.pts.clone()).collect();
    Ok((chained(runs)?, skins))
}

/// Whether the seam `path` closes on itself.
fn ring(path: &[Vec<[f64; 3]>]) -> bool {
    let ends = path.first().and_then(|r| r.first()).zip(path.last().and_then(|r| r.last()));
    path.len() > 1 && ends.is_some_and(|(&p, &q)| near(p, q))
}

/// The seam's edges one after another from one end to the other, each turned to run that way; a
/// ring's from its lowest corner round to it.
fn chained(mut runs: Path) -> Result<Path> {
    runs.retain(|r| r.len() > 1);
    let ends = |r: &Vec<[f64; 3]>| [r[0], r[r.len() - 1]];
    let meets =
        |p: [f64; 3], others: &[Vec<[f64; 3]>], me: usize| others.iter().enumerate().any(|(k, r)| k != me && ends(r).iter().any(|&q| near(p, q)));
    // an open end: an edge's end that meets no other edge; of the seam's two, the lowest (then
    // least x, then y), so the seam runs the same way however the part's faces are numbered
    // (their order changes with what the process built before: the gap-apart mitre after a
    // rolled tube was walked from the top and refused)
    let below = |p: [f64; 3], q: [f64; 3]| [2, 0, 1].iter().map(|&i| p[i] - q[i]).find(|d| d.abs() > 1e-6).is_some_and(|d| d < 0.0);
    let start = (0..runs.len())
        .flat_map(|k| {
            let [s, e] = ends(&runs[k]);
            [(!meets(s, &runs, k)).then_some((k, false, s)), (!meets(e, &runs, k)).then_some((k, true, e))]
        })
        .flatten()
        .reduce(|best, next| if below(next.2, best.2) { next } else { best })
        .map(|(k, turn, _)| (k, turn))
        .or_else(|| {
            // no open end: of the two edges at the ring's lowest corner, the one whose far end is lower
            (0..runs.len())
                .flat_map(|k| {
                    let [s, e] = ends(&runs[k]);
                    [(k, false, s, e), (k, true, e, s)]
                })
                .reduce(|best, next| {
                    let first = below(next.2, best.2) || (!below(best.2, next.2) && below(next.3, best.3));
                    if first { next } else { best }
                })
                .map(|(k, turn, ..)| (k, turn))
        });
    let Some((k, turn)) = start else { return Err(MitreRefusal::SeamNotOneRun) };
    let mut first = runs.swap_remove(k);
    if turn {
        first.reverse();
    }
    let mut path = vec![first];
    while !runs.is_empty() {
        let last = path.last().and_then(|r| r.last().copied()).ok_or(MitreRefusal::SeamNotOneRun)?;
        let Some(k) = runs.iter().position(|r| ends(r).iter().any(|&q| near(last, q))) else {
            return Err(MitreRefusal::SeamNotOneRun);
        };
        let mut next = runs.swap_remove(k);
        if !near(next[0], last) {
            next.reverse();
        }
        path.push(next);
    }
    Ok(path)
}

/// The stations along the seam (`path`, its edges in order), each a point and the seam's
/// direction there, and where each edge's stations start and end (indices; neighbours share one):
/// a straight edge's two ends, [`BEND_STATIONS`] round a curved one. The seam's two end stations
/// lie [`END_IN`] in; a ring's are one and the same. Round a curved edge the section planes fan about one line along the mitre's
/// normal `m`, where the planes square to the edge's two ends meet (two mitred angles: where their
/// bends' axes cross): square to the seam at both ends, and never crossing each other short of
/// that line. Planes square to the seam all the way cross where the seam curves tightest (2.83
/// mm in at the top of SM45's bend), and a section reaching deeper folded the loft (sm13).
/// `graded` adds stations along each straight edge, [`GRADE_FIRST`] in from each end and doubling
/// apart towards its middle, for one loft through the whole seam (two stations 31 mm apart beside
/// a bend's 0.6 mm swung that loft out to 3x the bead's volume, SM14).
fn stations(path: &[Vec<[f64; 3]>], m: [f64; 3], graded: bool) -> (Vec<([f64; 3], [f64; 3])>, Vec<usize>) {
    let mut out: Vec<([f64; 3], [f64; 3])> = Vec::new();
    let mut pieces = Vec::new();
    for pts in path {
        let n = pts.len();
        let (first, last) = (pts[0], pts[n - 1]);
        let chord = sub(last, first);
        let along = unit(chord);
        let straight = is_straight(pts);
        let length = dot(chord, chord).sqrt();
        if graded && straight && length > 2.0 * GRADE_FIRST {
            let mut steps = vec![0.0];
            let mut d = GRADE_FIRST;
            while 2.0 * d < length {
                steps.push(d);
                d *= 2.0;
            }
            let mut at: Vec<f64> = steps.iter().copied().chain(std::iter::once(length / 2.0)).chain(steps.iter().rev().map(|s| length - s)).collect();
            at.dedup_by(|x, y| (*x - *y).abs() < GRADE_FIRST / 2.0);
            for (j, s) in at.iter().enumerate() {
                if j == 0 && !out.is_empty() {
                    if let Some(prev) = out.last_mut() {
                        prev.1 = unit(add(prev.1, along));
                    }
                    continue;
                }
                out.push((add(first, scale(along, *s)), along));
            }
            pieces.push(out.len() - 1);
            continue;
        }
        let at: Vec<usize> = if straight {
            vec![0, n - 1]
        } else {
            let k = BEND_STATIONS.min(n).max(2);
            (0..k).map(|j| (j * (n - 1) + (k - 1) / 2) / (k - 1)).collect()
        };
        // (the seam runs on smoothly, its skins are a tangent chain: a straight edge that meets a curved one's
        // end has its tangent there. The chord to the next point leans off it by half a step, the sections
        // beside the bend then crossed short of its axis, and a crest 0.41 high was drawn 0.02)
        let beside = |p: [f64; 3]| {
            let run = path.iter().find(|r| is_straight(r) && (near(p, r[0]) || near(p, r[r.len() - 1])));
            run.map(|r| unit(sub(r[r.len() - 1], r[0])))
        };
        let chord = |i: usize| unit(sub(pts[(i + 1).min(n - 1)], pts[i.saturating_sub(1)]));
        let tangent = |i: usize| match i {
            _ if straight => along,
            i if i == 0 || i == n - 1 => beside(pts[i]).unwrap_or_else(|| chord(i)),
            i => chord(i),
        };
        let hub = if straight { None } else { pivot(pts[0], tangent(0), pts[n - 1], tangent(n - 1), m) };
        // the section plane's normal: square to the seam, or fanned about the hub
        let facing = |i: usize| match hub {
            Some(o) => {
                let f = cross(m, unit(sub(pts[i], o)));
                if dot(f, tangent(i)) < 0.0 { scale(f, -1.0) } else { f }
            }
            None => tangent(i),
        };
        for (j, &i) in at.iter().enumerate() {
            if j == 0 && !out.is_empty() {
                // shared with the edge before: one direction for both
                if let Some(prev) = out.last_mut() {
                    prev.1 = unit(add(prev.1, facing(i)));
                }
                continue;
            }
            out.push((pts[i], facing(i)));
        }
        pieces.push(out.len() - 1);
    }
    let mut starts = vec![0];
    starts.extend(pieces);
    if ring(path)
        && let [first, .., last] = out.as_mut_slice()
    {
        first.1 = unit(add(first.1, last.1));
        *last = *first;
        return (out, starts);
    }
    if let Some(s) = out.first_mut() {
        s.0 = add(s.0, scale(s.1, END_IN));
    }
    if let Some(s) = out.last_mut() {
        s.0 = sub(s.0, scale(s.1, END_IN));
    }
    (out, starts)
}

/// Whether a seam edge's points stand within [`STRAIGHT`] of its chord.
fn is_straight(pts: &[[f64; 3]]) -> bool {
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else { return true };
    let along = unit(sub(last, first));
    pts.iter().all(|&p| {
        let d = sub(p, first);
        let off = sub(d, scale(along, dot(d, along)));
        dot(off, off).sqrt() <= STRAIGHT
    })
}

/// Where the line through `p0` square to `t0` and the one through `p1` square to `t1` meet, both in
/// the plane square to `m`; `None` where they run (nearly) parallel.
fn pivot(p0: [f64; 3], t0: [f64; 3], p1: [f64; 3], t1: [f64; 3], m: [f64; 3]) -> Option<[f64; 3]> {
    let (l0, l1) = (cross(m, t0), cross(m, t1));
    let c = cross(l0, l1);
    let cc = dot(c, c);
    if cc < 1e-6 {
        return None;
    }
    let s = dot(cross(sub(p1, p0), l1), c) / cc;
    Some(add(p0, scale(l0, s)))
}

/// A skin point in a section (`a`, `b`) and its outward normal there.
#[derive(Clone, Copy)]
struct Skin {
    q: [f64; 2],
    n: [f64; 2],
}

/// The section's outline: its face over the skins, closed [`DIP`] below them, or with a gap
/// (each part's cut edge `e` from the mitre plane) through it along `bottom` (from the second
/// part to the first), the gap filled flush with the inner skins. `half` is how far across the
/// mitre it reaches each side; `skin(a)` the skin `a` from the mitre plane (the first part's for
/// `a > 0`); `room` how far out from the seam the section may reach before it crosses the next.
/// With it, how high the crest stands over the toes' line (or the seam, if farther out).
fn section(face: MitreFace, half: f64, e: f64, bottom: &[[f64; 2]], room: f64, skin: &dyn Fn(f64) -> Result<Skin>) -> Result<(Vec<Seg2>, f64)> {
    let eps = 0.01_f64.min(half / 4.0);
    let (sa, sb) = (skin(e + eps)?.n, skin(-(e + eps))?.n);
    // the corner's offset along both skins: `k` off each (a sharp corner's mitred offset)
    let corner = |k: f64| scale2(add2(sa, sb), k / (1.0 + dot2(sa, sb)).max(0.1));
    let low = |s: Skin| sub2(s.q, scale2(s.n, DIP));
    let (pa, pb) = (skin(half)?, skin(-half)?);
    // under the face, from the second part's toe to the first's
    let under: Vec<[f64; 2]> = if bottom.is_empty() {
        // (a part's skin lower than the seam, at a knee's step: down to it there too; the first part's only where the
        // seam is read on the second one, a hopper's wall inside its spout's, W590)
        let (own, foot) = (skin(eps)?, skin(-eps)?);
        let stands_back = |s: Skin| dot2(s.q, s.n) < -TOUCH;
        vec![if stands_back(foot) {
            [DIP, foot.q[1] - DIP]
        } else if stands_back(own) {
            [-DIP, own.q[1] - DIP]
        } else {
            corner(-DIP)
        }]
    } else {
        bottom.to_vec()
    };
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: v2(a), b: v2(b) };
    let closing = |segs: &mut Vec<Seg2>| {
        let mut pts = vec![low(pb)];
        pts.extend(under.iter().copied());
        pts.push(low(pa));
        segs.extend(pts.windows(2).map(|w| line(w[0], w[1])));
    };
    let bisector = unit2(add2(sa, sb));
    // the crest `h` out from the seam, or on an inside corner from the line between the toes,
    // which lies farther out (B23-4: measured from the seam there, the face was hollow).
    // shortcut: round an inside bend too tight for that, midway from that line to where the
    // sections cross, so the straight edge beside it tapers; upgrade with a trimmed corner
    let crest = |h: f64, p: Skin, q: Skin| {
        let off = |s: Skin| dot2(s.q, perp(bisector));
        let on = add2(p.q, scale2(sub2(q.q, p.q), off(p) / (off(p) - off(q))));
        let rise = dot2(on, bisector).max(0.0);
        let most = if rise < room { (rise + room) / 2.0 } else { 0.0 };
        let out = (h + rise).min(most.max(h));
        (scale2(bisector, out), out - rise)
    };
    let mut height = f64::INFINITY;
    let mut segs = Vec::new();
    match face {
        MitreFace::Mark { .. } => {
            // (round a bend the section stands aslant to the skin: as high square to it)
            let high = |s: Skin| add2(s.q, scale2(s.n, MARK_HEIGHT / dot2(s.n, s.n).max(0.1)));
            let square = f64::midpoint(dot2(sa, sa), dot2(sb, sb));
            // (across a gap the skins, run on over it, meet farther out than the parts' edges at an outside corner, farther in at an inside one)
            let out = if e > 0.0 { f64::midpoint(dot2(skin(e + eps)?.q, sa), dot2(skin(-(e + eps))?.q, sb)) } else { 0.0 };
            let top = scale2(add2(sa, sb), (MARK_HEIGHT + out) / (square + dot2(sa, sb)).max(0.1));
            segs.extend([line(low(pa), high(pa)), line(high(pa), top), line(top, high(pb)), line(high(pb), low(pb))]);
            closing(&mut segs);
        }
        MitreFace::Convex { h, .. } => {
            let (crest, over) = crest(h, pa, pb);
            height = over;
            // the arc through the toes, run on RUN_PAST beyond each under its skin: no edge of
            // the bead lies on a skin (a fitted loft wanders across it, and wide toes' cut
            // failed, SM14)
            // (touching only: across a gap the run-on broke the cut, SM14 round 5)
            match arc3(pa.q, crest, pb.q) {
                Seg2::Arc { center, radius, start, sweep } if e == 0.0 => {
                    let more = (RUN_PAST / radius).min(0.2).copysign(sweep);
                    let (start, sweep) = (start - more, sweep + 2.0 * more);
                    let at = |t: f64| [center.x + radius * t.det_cos(), center.y + radius * t.det_sin()];
                    let (from, to) = (at(start), at(start + sweep));
                    segs.push(Seg2::Arc { center, radius, start, sweep });
                    let mut pts = vec![to];
                    pts.extend(under.iter().copied());
                    pts.push(from);
                    segs.extend(pts.windows(2).map(|w| line(w[0], w[1])));
                }
                flat => {
                    segs.extend([line(low(pa), pa.q), flat, line(pb.q, low(pb))]);
                    closing(&mut segs);
                }
            }
        }
        MitreFace::Blended { h, w, .. } => {
            // Convex's crest: Blended is its face run out
            let (crest, over) = crest(h, skin(e + w / 2.0)?, skin(-(e + w / 2.0))?);
            height = over;
            // level at the crest, towards the first part; each skin's tangent towards the seam
            let level = toward(perp(bisector), 1.0);
            // each skin's tangent towards the seam, lifted RUN_OUT_LIFT off the skin
            let lift = |n: [f64; 2], sign: f64| {
                let n = unit2(n);
                add2(scale2(toward(perp(n), sign), RUN_OUT_LIFT.det_cos()), scale2(n, RUN_OUT_LIFT.det_sin()))
            };
            // each run-out starts RUN_DEPTH under its skin, so far past the toe that, rising at the
            // lift, it comes through the skin there: no edge of the bead lies on a skin, where a
            // loft fitted round the bend wanders across it and no cut goes through (SM14)
            let run_in = RUN_DEPTH * RUN_OUT_LIFT.det_cos() / RUN_OUT_LIFT.det_sin();
            let (oa, ob) = (skin(half + run_in)?, skin(-(half + run_in))?);
            let start = |s: Skin| sub2(s.q, scale2(unit2(s.n), RUN_DEPTH));
            let (sa0, sb0) = (start(oa), start(ob));
            let (ta, tb) = (lift(oa.n, -1.0), lift(ob.n, 1.0));
            let k = (half + run_in) / 2.5;
            segs.extend([
                Seg2::Cubic { p0: v2(sa0), p1: v2(add2(sa0, scale2(ta, k))), p2: v2(add2(crest, scale2(level, k))), p3: v2(crest) },
                Seg2::Cubic { p0: v2(crest), p1: v2(sub2(crest, scale2(level, k))), p2: v2(add2(sb0, scale2(tb, k))), p3: v2(sb0) },
            ]);
            let mut pts = vec![sb0];
            pts.extend(under.iter().copied());
            pts.push(sa0);
            segs.extend(pts.windows(2).map(|w| line(w[0], w[1])));
        }
    }
    Ok((segs, height))
}

/// The arc from `p` through `q` to `r`.
pub(crate) fn arc3(p: [f64; 2], q: [f64; 2], r: [f64; 2]) -> Seg2 {
    let d = 2.0 * (p[0] * (q[1] - r[1]) + q[0] * (r[1] - p[1]) + r[0] * (p[1] - q[1]));
    if d.abs() < 1e-12 {
        return Seg2::Line { a: v2(p), b: v2(r) };
    }
    let s = |v: [f64; 2]| dot2(v, v);
    let c = [
        (s(p) * (q[1] - r[1]) + s(q) * (r[1] - p[1]) + s(r) * (p[1] - q[1])) / d,
        (s(p) * (r[0] - q[0]) + s(q) * (p[0] - r[0]) + s(r) * (q[0] - p[0])) / d,
    ];
    let angle = |v: [f64; 2]| (v[1] - c[1]).det_atan2(v[0] - c[0]);
    let tau = std::f64::consts::TAU;
    let start = angle(p);
    let ccw = (angle(r) - start).rem_euclid(tau);
    let sweep = if (angle(q) - start).rem_euclid(tau) < ccw { ccw } else { ccw - tau };
    let radius = s(sub2(p, c)).sqrt();
    Seg2::Arc { center: v2(c), radius, start, sweep }
}

/// A part's thickness: the nearest flat face facing back from one of its flat `skins`.
pub(crate) fn thickness(body: &Body, skins: &[usize]) -> Option<f64> {
    skins
        .iter()
        .filter_map(|&s| Some((arr(body.planar_face(s)?.origin), normal(body, s)?)))
        .flat_map(|(o, n)| {
            (0..body.face_count()).filter_map(move |f| {
                let m = normal(body, f)?;
                (dot(m, n) < -1.0 + 1e-6).then(|| body.planar_face(f).map(|q| dot(sub(o, arr(q.origin)), n))).flatten()
            })
        })
        .filter(|&d| d > TOUCH)
        .min_by(f64::total_cmp)
}

/// The thinner of two mitred parts' walls along the seam `path` (AlexanderMech, 21 Dec), the same
/// whichever was picked first: the first part's from its `skins`, the second's from those at the
/// edges of its cut face `fb` nearest the seam's.
fn thinner((a, skins): (&Body, &[usize]), (b, fb): (&Body, usize), path: &[Vec<[f64; 3]>]) -> Option<f64> {
    let edges = normal(b, fb).map(|n| outline(cut_edges(b, fb, n))).unwrap_or_default();
    let mate = |pts: &Vec<[f64; 3]>| {
        let middle = scale(add(*pts.first()?, *pts.last()?), 0.5);
        let off = |e: &CutEdge| b.closest_to_point(&[], &[e.edge], middle).ok().flatten().map(|c| c.distance);
        edges.iter().filter_map(|e| Some((off(e)?, e.skin))).min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, skin)| skin)
    };
    let mates: Vec<usize> = path.iter().filter_map(mate).collect();
    [thickness(a, skins), thickness(b, &mates)].into_iter().flatten().reduce(f64::min)
}

/// The flush mark's width on a plate `t` thick, as a square butt's (Q98).
pub(crate) fn mark_width(t: f64) -> f64 {
    if t > 10.0 { 5.0 } else { t }
}

fn normal(body: &Body, f: usize) -> Option<[f64; 3]> {
    body.face_plane_normal(f).ok().flatten().map(|n| n.value)
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn near(p: [f64; 3], q: [f64; 3]) -> bool {
    let d = sub(p, q);
    dot(d, d) <= TOUCH * TOUCH
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}

fn v2(p: [f64; 2]) -> Vec2 {
    Vec2::new(p[0], p[1])
}

fn add2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale2(a: [f64; 2], k: f64) -> [f64; 2] {
    [a[0] * k, a[1] * k]
}

fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn unit2(a: [f64; 2]) -> [f64; 2] {
    let l = dot2(a, a).sqrt();
    if l > 0.0 { scale2(a, 1.0 / l) } else { [0.0, 1.0] }
}

fn perp(a: [f64; 2]) -> [f64; 2] {
    [-a[1], a[0]]
}

/// `a` or its opposite, whichever runs towards `sign` across the mitre.
fn toward(a: [f64; 2], sign: f64) -> [f64; 2] {
    if a[0] * sign >= 0.0 { a } else { scale2(a, -1.0) }
}

#[cfg(test)]
mod tests {
    use super::{chained, cut_back, ring, stations};

    /// A seam that closes on itself (W118) is walked from its lowest corner whatever order its
    /// edges come in, and ends in the section it starts with: a 10 x 20 ring in the plane x = 0,
    /// where its first edge (along +y) and its last (down) meet, that section lies at 45°.
    #[test]
    fn a_ring_ends_in_the_section_it_starts_with() {
        let p = [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 10.0, 20.0], [0.0, 0.0, 20.0]];
        let side = |k: usize| vec![p[k], p[(k + 1) % 4]];
        let path = chained(vec![side(2), side(0), side(3), side(1)]).unwrap();
        assert!(ring(&path) && path[0] == side(0), "from the lowest corner along the bottom: {path:?}");
        assert_eq!(path, chained(vec![side(1), side(3), side(0), side(2)]).unwrap(), "the same way round");
        let (at, starts) = stations(&path, [1.0, 0.0, 0.0], false);
        assert_eq!((at.len(), starts), (5, vec![0, 1, 2, 3, 4]), "one station a corner, the first again last");
        assert_eq!(at[0], at[4]);
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((at[0].1[1] - half).abs() < 1e-12 && (at[0].1[2] + half).abs() < 1e-12, "at 45°: {:?}", at[0]);
    }

    /// B4-11: a seam 35 up and 35 out beside one that ends 25 out ends there too, whichever end of it
    /// that is and whichever way the other runs; beside one as long or longer it stays.
    #[test]
    fn a_seam_ends_where_the_other_part_s_does() {
        let seam = |out: f64, up: f64| vec![vec![[out, 0.0, 0.0], [0.0, 0.0, 0.0]], vec![[0.0, 0.0, 0.0], [0.0, 0.0, up]]];
        let turned = |path: &[Vec<[f64; 3]>]| path.iter().rev().map(|run| run.iter().rev().copied().collect()).collect::<Vec<Vec<_>>>();
        let whole = seam(35.0, 35.0);
        for (mate, want) in [((25.0, 35.0), (25.0, 35.0)), ((35.0, 20.0), (35.0, 20.0)), ((25.0, 20.0), (25.0, 20.0)), ((50.0, 40.0), (35.0, 35.0))] {
            let (mate, want) = (seam(mate.0, mate.1), seam(want.0, want.1));
            assert_eq!(cut_back(whole.clone(), &mate), want);
            assert_eq!(cut_back(whole.clone(), &turned(&mate)), want, "the other part's read the other way");
            assert_eq!(cut_back(turned(&whole), &mate), turned(&want));
        }
        // up the upright only: the whole run along the bottom goes
        assert_eq!(cut_back(whole.clone(), &[vec![[0.0, 0.0, 5.0], [0.0, 0.0, 35.0]]]), vec![vec![[0.0, 0.0, 5.0], [0.0, 0.0, 35.0]]]);
    }

    /// The seam runs from its lowest open end whatever order its edges come in: a part's faces are
    /// numbered differently after other work in the process (the gap-apart mitre after a rolled
    /// tube was walked from the top and refused).
    #[test]
    fn a_seam_runs_from_its_lowest_end_whatever_order_its_edges_come_in() {
        let top = vec![[0.0, 0.0, 35.0], [0.0, 0.0, 4.0]];
        let bend = vec![[0.0, 0.0, 4.0], [2.0, -2.0, 0.5], [4.0, -4.0, 0.0]];
        let bottom = vec![[35.0, -35.0, 0.0], [4.0, -4.0, 0.0]];
        let a = chained(vec![top.clone(), bend.clone(), bottom.clone()]).unwrap();
        let b = chained(vec![bottom, bend, top]).unwrap();
        assert_eq!(a, b, "the same way round");
        assert_eq!(a[0][0], [35.0, -35.0, 0.0], "from the lowest end");
    }
}
