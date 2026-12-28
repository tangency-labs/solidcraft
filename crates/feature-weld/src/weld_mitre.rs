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
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, KernelError, boolean, loft_regions};

use crate::weld_groove::MARK_HEIGHT;

/// The toes' default width across a touching mitre (mm, 18 Dec).
pub const MITRE_TOES: f64 = 4.0;
/// How steeply Blended's run-out comes through each skin at its toe (radians, 5°). shortcut:
/// exactly tangent, the cut by the part finds the bead face and the skin within its zone all along
/// a band at the toe and refuses (SM14); 5° parts them 0.01 mm within 0.1 mm of the toe. Upgrade
/// if the kernel cuts tangent contacts.
const RUN_OUT_LIFT: f64 = 5.0 * std::f64::consts::PI / 180.0;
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
    let (na, nb, pa, pb) = (normal(a, fa)?, normal(b, fb)?, a.planar_face(fa)?, b.planar_face(fb)?);
    let gap = dot(sub(arr(pb.origin), arr(pa.origin)), na);
    // (the planes first: every face of every part is asked)
    if dot(na, nb) >= -1.0 + 1e-6 || gap <= -TOUCH || gap > GAP_CAP {
        return None;
    }
    let edges = cut_edges(a, fa, na);
    let leans = |sharp: bool| edges.iter().any(|e| if sharp { e.lean < -OBLIQUE } else { e.lean > OBLIQUE });
    let mitre = dot(na, nb) < -1.0 + 1e-6 && gap > -TOUCH && gap <= GAP_CAP && leans(true) && leans(false);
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
pub fn mitre_weld([(a, fa), (b, fb)]: [(&Body, usize); 2], face: MitreFace, inside: bool, picked: &[[f64; 3]]) -> Result<Body> {
    let picks = [(a, fa), (b, fb)];
    let (sections, pieces) = mitre_sections(picks, face, inside, picked, false)?;
    // edge by edge, joined; where the kernel will not join two pieces on their shared section
    // (Blended's cubic faces, sm13: "the union deleted face 5"; their cut pieces neither, SM14),
    // one loft through every station, graded along the straight edges
    let body = match joined(&sections, &pieces) {
        Ok(Some(body)) => body,
        Ok(None) | Err(_) => loft_regions(&mitre_sections(picks, face, inside, picked, true)?.0)?,
    };
    // each part cut out of the bead where it dips in.
    // shortcut: a cut the kernel refuses (SMLib "no radial sector" on the inside seam's lofted bead
    // round a bend, F5) leaves the bead as lofted there, its dips into that part kept; upgrade when
    // the kernel cuts it
    let mut body = body;
    for part in [a, b] {
        match boolean(&body, part, BoolOp::Cut) {
            Ok(Some(cut)) => body = cut,
            Ok(None) => return Err(MitreRefusal::NothingLeft),
            Err(_) => {}
        }
    }
    Ok(body)
}

/// [`mitre_weld`]'s sections, station by station, and where each seam edge starts; `graded` as
/// [`stations`] takes it.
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
    Ok((sections, pieces))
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
            Some(CutEdge { edge, skin, lean: dot(arr(m), n), pts })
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
    let under: Vec<[f64; 2]> = if bottom.is_empty() { vec![corner(-DIP)] } else { bottom.to_vec() };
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
fn arc3(p: [f64; 2], q: [f64; 2], r: [f64; 2]) -> Seg2 {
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
fn thickness(body: &Body, skins: &[usize]) -> Option<f64> {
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
fn mark_width(t: f64) -> f64 {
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
