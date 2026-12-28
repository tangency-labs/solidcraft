//! One bead round the walls of a hollow end whose corners are bent between walls that lean (a hopper folded from sheet,
//! W629). The end's cut through such a bend is no round of one radius, and the metal leans more there than in the walls,
//! so no one section can be swept round: it is read station by station and lofted.

use solidcraft_kernel::{Body, loft_regions, tangent_face_chain_of_faces};

use super::super::{Path, chained, is_straight, joined, on_run, ring, ring_lofts, stations};
use super::{
    END_IN, MitreFace, MitreRefusal, MitreRun, READ, Result, TOUCH, WallEdge, add, arr, dot, normal, out_of, outward, scale, sections_and_height, sub,
};
use solidcraft_geom::Seg2Geom as _;

/// How much the step between the two parts may differ from a flat wall's middle to its ends (mm) for one section all along
/// it: what the builders take as touching. (This module's own [`TOUCH`] is 0.001.)
const WALL_SAME: f64 = crate::weld_build::TOUCH;

/// The bead along the walls and bends `on`, each running on smoothly into the next.
///
/// # Errors
/// [`MitreRefusal::WallsDiffer`] where a sharp corner lies between them, or the bead would fold in a tight bend.
pub(super) fn laid(picks: [(&Body, usize); 2], face: MitreFace, on: &[WallEdge]) -> Result<(Body, MitreRun)> {
    let [(a, fa), (b, _)] = picks;
    let n = normal(a, fa).ok_or(MitreRefusal::NotMitre)?;
    let skins: Vec<usize> = on.iter().map(|w| w.skin).collect();
    let chain = tangent_face_chain_of_faces(a, skins.get(..1).unwrap_or_default(), solidcraft_geom::TANGENT_CHAIN)?;
    if skins.iter().any(|skin| !chain.contains(skin)) {
        return Err(MitreRefusal::WallsDiffer);
    }
    let edges = a.edge_faces_and_points();
    let course: Path = on.iter().filter_map(|w| edges.get(w.edge)).map(|(_, pts)| pts.iter().map(|&p| arr(p)).collect()).collect();
    let beside: Vec<(usize, Vec<[f64; 3]>)> = skins.iter().copied().zip(course.iter().cloned()).collect();
    let mates: Vec<usize> = on.iter().map(|w| w.mate[0]).collect();
    let path = chained(course)?;
    // the section at a station, its plane square to `t` there: from the wall that stands out further, as in a wall's middle
    let stands = |at: [f64; 3]| {
        let skin = beside.iter().find(|(_, pts)| on_run(pts, at).is_some()).map(|(skin, _)| *skin);
        let out = skin.and_then(|skin| outward(a, n, skin, at))?;
        let to = b.closest_to_point(&[], &mates, at).ok().flatten()?.to;
        Some((out, dot(sub(to, at), out)))
    };
    let section = |at: [f64; 3], t: [f64; 3]| {
        let (out, step) = stands(at).ok_or(MitreRefusal::SeamNotOneRun)?;
        // (a flat wall has its middle's section to its ends, `back` from there: the other part's round may have started
        // by then, and the mark lay lower against that part all along the wall)
        let wall = path.iter().find(|run| is_straight(run) && on_run(run, at).is_some());
        let middle = wall.and_then(|run| Some(scale(add(*run.first()?, *run.last()?), 0.5)));
        let own = middle.and_then(|m| stands(m).map(|(out, own)| (m, out, own))).filter(|(.., own)| (own - step).abs() < WALL_SAME);
        let back = own.map_or(0.0, |(m, ..)| dot(sub(at, m), t));
        let (at, out, step) = own.unwrap_or((at, out, step));
        let from = add(at, scale(out, step.max(0.0)));
        let middle = vec![vec![sub(from, scale(t, READ)), add(from, scale(t, READ))]];
        let (sections, _, height) = sections_and_height(picks, face, &middle, &skins, false)?;
        let (mut plane, region) = sections.into_iter().next().ok_or(MitreRefusal::SeamNotOneRun)?;
        // (a seam's first section lies END_IN along it)
        plane.origin = add(arr(plane.origin), scale(t, back + READ - END_IN)).into();
        Ok::<_, MitreRefusal>((plane, region, height))
    };
    let lofted = |graded: bool| -> Result<(Vec<Body>, f64)> {
        let (along, pieces) = stations(&path, scale(n, -1.0), graded);
        let mut sections = Vec::with_capacity(along.len());
        let mut least = f64::INFINITY;
        for (k, &(at, t)) in along.iter().enumerate() {
            let (plane, region, height) = section(at, t)?;
            // how far out the sections beside this one cross it, as in a bore's bends
            let up = arr(plane.y);
            let crossed = [k.checked_sub(1), k.checked_add(1)].into_iter().flatten().filter_map(|j| along.get(j));
            let room = crossed.map(|&(q, s)| dot(sub(q, at), s) / dot(up, s)).filter(|&d| d > 0.0).fold(f64::INFINITY, f64::min);
            let points = region.outer.segs.iter().flat_map(|seg| (0..=4).map(move |k| seg.point_at(f64::from(k) / 4.0)));
            if points.map(|p| p.y).fold(0.0, f64::max) > room - TOUCH {
                return Err(MitreRefusal::WallsDiffer);
            }
            least = least.min(height);
            sections.push((plane, region));
        }
        let bodies = match (graded, ring(&path)) {
            (false, _) => vec![joined(&sections, &pieces)?.ok_or(MitreRefusal::NothingLeft)?],
            (true, true) => ring_lofts(&sections, &pieces)?,
            (true, false) => vec![loft_regions(&sections)?],
        };
        Ok((bodies, least))
    };
    let (bodies, height) = lofted(false).or_else(|_| lofted(true))?;
    let [body] = bodies.as_slice() else { return Err(MitreRefusal::WallsDiffer) };
    let (body, uncut) = out_of(body, picks)?;
    let lower = match face {
        MitreFace::Convex { h, .. } | MitreFace::Blended { h, .. } if height < h - TOUCH => Some([h, height]),
        _ => None,
    };
    Ok((body, MitreRun { ring: ring(&path), lower, uncut, run: None, apart: false }))
}
