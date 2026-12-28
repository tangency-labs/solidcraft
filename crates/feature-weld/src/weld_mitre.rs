//! Butt welds on a touching mitre (B18 SM45, decided 18 Dec): two parts cut on one plane, their
//! cut faces touching (two mitred angles). The seam is where the first part's cut meets its outer
//! skin: up the upright, round the bend, along the bottom. One body centred on the mitre plane
//! runs the whole seam. At each station its section lies square to the seam (round a bend, fanned
//! about the line where the bend's end sections meet, so no two cross: [`stations`]), `a` across the mitre
//! (towards the first part) and `b` out of the parts:
//!
//! - [`MitreFace::Mark`] (Standard and Flat): the flush mark, the plate's thickness across (5 mm
//!   on plates over 10 mm, as a square butt's), [`MARK_HEIGHT`] off both skins;
//! - [`MitreFace::Convex`]: an arc through the toes (each on its part's skin `w / 2` from the mitre
//!   plane) and the crest, `h` out from the seam along the bisector of the two skins;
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
//! A seam that closes on itself is refused whole; several of its edges picked are laid along
//! ([`mitre_weld`]). A concave face is the caller's refusal (not offered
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

/// The bead's face on a touching mitre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MitreFace {
    /// Standard and Flat: the flush mark.
    Mark,
    /// An arc through the toes `w` apart, its crest `h` out at the seam.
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
    /// The seam closes on itself (a mitred tube's ring): not built yet.
    #[error("the touching mitre's seam closes on itself: not built yet")]
    SeamClosed,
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

/// The bead on the touching mitre of face `fa` of `a` and face `fb` of `b`: along the outside
/// seam (where the first part comes to a sharp edge), or the inside one if `inside`. Where the seam
/// closes on itself (a mitred box section), along the edges of it that `picked`, the points picked
/// on them, name, where they name several.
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
    [(a, fa), (b, fb)]: [(&Body, usize); 2],
    face: MitreFace,
    inside: bool,
    picked: &[[f64; 3]],
    graded: bool,
) -> Result<(Vec<(Plane, Region2)>, Vec<usize>)> {
    let gap = mitre_gap(a, fa, b, fb).ok_or(MitreRefusal::NotMitre)?;
    // each part's cut edge, this far from the gap's middle (the mitre plane)
    let e = if gap > TOUCH { gap / 2.0 } else { 0.0 };
    let n = normal(a, fa).ok_or(MitreRefusal::NotMitre)?;
    let edges = cut_edges(a, fa, n);
    let lean = |e: &&CutEdge| if inside { -e.lean } else { e.lean };
    // of skins leaning alike (an angle's upright inner face and its bottom's free end both face
    // the same way, F5), the longest edge: the end's edge runs only the sheet's thickness, and
    // the kernel's edge order, which changes run to run, picked either.
    // shortcut: the longest of tied edges is the seam's, wrong where a part's end is longer than
    // its seam skin; upgrade to the longest tangent chain if such a mitre turns up
    let length = |e: &CutEdge| e.pts.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum::<f64>();
    let seed = edges
        .iter()
        .filter(|e| lean(e) < -OBLIQUE)
        .min_by(|x, y| {
            let d = lean(x) - lean(y);
            if d.abs() > 1e-9 { d.total_cmp(&0.0) } else { length(y).total_cmp(&length(x)) }
        })
        .ok_or(MitreRefusal::NotMitre)?;
    let skins = solidcraft_kernel::tangent_face_chain_of_faces(a, &[seed.skin], solidcraft_geom::TANGENT_CHAIN)?;
    let runs: Vec<Vec<[f64; 3]>> = edges.iter().filter(|e| e.skin == seed.skin || skins.contains(&e.skin)).map(|e| e.pts.clone()).collect();
    let m = scale(n, -1.0);
    let path = match chained(runs) {
        // a ring (a mitred box section): the edges of it picked, on either part's side of the gap
        Err(MitreRefusal::SeamClosed) => {
            let on = |e: &CutEdge, q: [f64; 3]| a.closest_to_point(&[], &[e.edge], q).ok().flatten().is_some_and(|c| c.distance <= gap + TOUCH);
            let named: Vec<Vec<[f64; 3]>> = edges.iter().filter(|e| picked.iter().any(|&q| on(e, q))).map(|e| e.pts.clone()).collect();
            if named.len() < 2 {
                return Err(MitreRefusal::SeamClosed);
            }
            chained(named)?
        }
        path => path?,
    };
    let (along, pieces) = stations(&path, m, graded);
    // across a gap each toe lies its half of the width out from its own part's edge
    let half = e + match face {
        MitreFace::Mark => mark_width(thickness(a, &skins).unwrap_or(MITRE_TOES / 2.0)) / 2.0,
        MitreFace::Convex { w, .. } => w / 2.0,
        MitreFace::Blended { w, o, .. } => w / 2.0 + o,
    };
    let reach = 4.0 * (half + MARK_HEIGHT + 1.0)
        + match face {
            MitreFace::Mark => 0.0,
            MitreFace::Convex { h, .. } | MitreFace::Blended { h, .. } => 4.0 * h,
        };
    let mut sections = Vec::with_capacity(along.len());
    for &(seam, t) in &along {
        // the first part's seam, moved to the gap's middle
        let p = sub(seam, scale(m, e));
        let mut u = unit(cross(t, m));
        let probe = add(p, scale(u, 0.05));
        if a.contains(probe.into()) || b.contains(probe.into()) {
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
        // across a gap: where each part's inner skin is, beside its cut edge (the ray leaving it)
        let inner = |at: f64| -> Result<[f64; 2]> {
            let part = if at > 0.0 { a } else { b };
            let from = add(add(p, scale(m, at)), scale(u, reach));
            let hits = part.face_hits_by_ray(from, scale(u, -1.0))?;
            let out = hits.get(1).ok_or(MitreRefusal::NoSkin { part: if at > 0.0 { "Left" } else { "Right" }, a: at.abs(), at: p })?;
            Ok([at, dot(sub(out.point, p), u)])
        };
        let bottom = if e > 0.0 {
            let eps = 0.01_f64.min(half / 4.0);
            let (ia, ib) = (inner(e + eps)?, inner(-(e + eps))?);
            // into each part by DIP, its inner seam, across the gap flush with the inner skins
            vec![[-e - DIP, ib[1] + DIP], [-e, ib[1]], [e, ia[1]], [e + DIP, ia[1] + DIP]]
        } else {
            Vec::new()
        };
        let segs = section(face, half, e, &bottom, &skin)?;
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

/// The seam's edges one after another from one end to the other, each turned to run that way.
fn chained(mut runs: Vec<Vec<[f64; 3]>>) -> Result<Vec<Vec<[f64; 3]>>> {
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
        .map(|(k, turn, _)| (k, turn));
    let Some((k, turn)) = start else {
        return Err(if runs.is_empty() { MitreRefusal::SeamNotOneRun } else { MitreRefusal::SeamClosed });
    };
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
/// lie [`END_IN`] in. Round a curved edge the section planes fan about one line along the mitre's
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
        let straight = pts.iter().all(|&p| {
            let d = sub(p, first);
            let off = sub(d, scale(along, dot(d, along)));
            dot(off, off).sqrt() <= STRAIGHT
        });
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
        let tangent = |i: usize| if straight { along } else { unit(sub(pts[(i + 1).min(n - 1)], pts[i.saturating_sub(1)])) };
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
    if let Some(s) = out.first_mut() {
        s.0 = add(s.0, scale(s.1, END_IN));
    }
    if let Some(s) = out.last_mut() {
        s.0 = sub(s.0, scale(s.1, END_IN));
    }
    (out, starts)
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
/// `a > 0`).
fn section(face: MitreFace, half: f64, e: f64, bottom: &[[f64; 2]], skin: &dyn Fn(f64) -> Result<Skin>) -> Result<Vec<Seg2>> {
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
    let mut segs = Vec::new();
    match face {
        MitreFace::Mark => {
            let high = |s: Skin| add2(s.q, scale2(s.n, MARK_HEIGHT));
            segs.extend([line(low(pa), high(pa)), line(high(pa), corner(MARK_HEIGHT)), line(corner(MARK_HEIGHT), high(pb)), line(high(pb), low(pb))]);
            closing(&mut segs);
        }
        MitreFace::Convex { h, .. } => {
            let crest = scale2(bisector, h);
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
        MitreFace::Blended { h, .. } => {
            let crest = scale2(bisector, h);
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
    Ok(segs)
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
    use super::chained;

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
