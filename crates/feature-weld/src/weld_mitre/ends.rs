//! The tapered and rounded ends of a mitre bead (B23-7): it falls to both skins over as much length
//! as it stands high, as an edge weld's cap does ([`end_tool`]).

use solidcraft_geom::Seg2Geom as _;

use super::rims::{Drawn, Rim};
use super::{
    Body, BoolOp, CutEdge, END_IN, MitreFace, MitreRefusal, OBLIQUE, Plane, Region2, Result, TOUCH, add, arr, boolean, cross, cut_edges, dot,
    mitre_gap, mitre_sections, near, normal, on_run, outline, ring, scale, seam_paths, sub, unit,
};
use crate::weld_edge::{EdgeEnd, end_tool};

/// How many steps a section's outline is read in along each of its curves, for its height.
const STEPS: u32 = 32;

/// `beads`, [`super::mitre_weld`]'s for the same arguments, with their start and last end shaped as
/// `ends`. The start is the end nearest `start`, else the seam's lowest. A ring has no ends, and an
/// end where the weld goes on round the corner along another edge `picked` stays square.
///
/// # Errors
/// [`MitreRefusal`].
pub fn shaped_ends(
    beads: &[Body],
    picks: [(&Body, usize); 2],
    face: MitreFace,
    inside: bool,
    picked: &[[f64; 3]],
    ends: [EdgeEnd; 2],
    start: Option<[f64; 3]>,
) -> Result<Vec<Body>> {
    let (seams, skins) = seam_paths(picks, inside, picked)?;
    if seams.len() != beads.len() || seams.iter().any(|path| ring(path)) {
        return Ok(beads.to_vec());
    }
    seams.iter().zip(beads).map(|(path, bead)| one_shaped(bead, picks, face, (path.as_slice(), skins.as_slice()), picked, ends, start)).collect()
}

/// Whether the weld goes on round the corner at an end of the seam: another edge `picked` meets it.
#[must_use]
pub fn seam_goes_on(picks: [(&Body, usize); 2], inside: bool, picked: &[[f64; 3]]) -> bool {
    seam_paths(picks, inside, picked).is_ok_and(|(seams, _)| seams.iter().any(|path| !ring(path) && goes_on(picks, path, picked).contains(&true)))
}

/// [`shaped_ends`] of the one `bead` along `path`, `skins` the first part's beside it.
fn one_shaped(
    bead: &Body,
    picks: [(&Body, usize); 2],
    face: MitreFace,
    (path, skins): (&[Vec<[f64; 3]>], &[usize]),
    picked: &[[f64; 3]],
    ends: [EdgeEnd; 2],
    start: Option<[f64; 3]>,
) -> Result<Body> {
    let points: Vec<[f64; 3]> = path.iter().flatten().copied().collect();
    let ([head, next, ..], [.., before, tail]) = (points.as_slice(), points.as_slice()) else { return Ok(bead.clone()) };
    let off = |p: [f64; 3]| start.map_or(0.0, |s| dot(sub(s, p), sub(s, p)));
    let [at_head, at_tail] = if off(*tail) < off(*head) { [ends[1], ends[0]] } else { ends };
    let on = goes_on(picks, path, picked);
    let shapes = [if on[0] { EdgeEnd::Square } else { at_head }, if on[1] { EdgeEnd::Square } else { at_tail }];
    let shaped = shapes.iter().filter(|&&end| end != EdgeEnd::Square).count();
    if shaped == 0 {
        return Ok(bead.clone());
    }
    let long = points.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum::<f64>() / shaped as f64;
    // (at a leaning rim the section read in the seam's middle, as the bead's own, W618b)
    let drawn = Drawn::of(picks, &path.to_vec());
    let (sections, _) = mitre_sections(picks, face, &drawn.path, skins, false)?;
    let mut body = bead.clone();
    let sites = [(shapes[0], sections.first(), sub(*head, *next)), (shapes[1], sections.last(), sub(*tail, *before))];
    for (k, (end, site, way)) in sites.into_iter().enumerate() {
        let (Some(site), true) = (site, end != EdgeEnd::Square) else { continue };
        for tool in end_tools(picks, site, way, end, long, drawn.rim(k))? {
            body = boolean(&body, &tool, BoolOp::Cut)?.ok_or(MitreRefusal::NothingLeft)?;
        }
    }
    Ok(body)
}

/// What to cut from the bead for its end `end` at its end section `(plane, region)`, `way` out of the
/// bead there and at most `long` of it taken: over an outside corner what stands higher than the fall
/// over either skin, over an inside one what stands higher over both, over level skins the one fall. At a leaning `rim` it
/// falls to that, over each skin square to it.
fn end_tools(
    [(a, fa), (b, fb)]: [(&Body, usize); 2],
    (plane, region): &(Plane, Region2),
    way: [f64; 3],
    end: EdgeEnd,
    long: f64,
    rim: Option<&Rim>,
) -> Result<Vec<Body>> {
    let at = mitre_gap(a, fa, b, fb).ok_or(MitreRefusal::NotMitre)? / 2.0 + END_IN;
    let (p, m, u) = (arr(plane.origin), arr(plane.x), arr(plane.y));
    let square = unit(cross(m, u));
    let out = if dot(square, way) < 0.0 { scale(square, -1.0) } else { square };
    // a point of each part's skin beside the seam, and the skin's normal there
    let skin = |part: &Body, name: &'static str, at: f64| -> Result<([f64; 3], [f64; 3])> {
        let missing = || MitreRefusal::NoSkin { part: name, a: at.abs(), at: p };
        let from = add(add(p, scale(m, at)), u);
        let (d, f) = part.raycast_face(from.into(), scale(u, -1.0).into()).ok_or_else(missing)?;
        let q = sub(from, scale(u, d));
        let n = part.face_normal_at(f, q.into()).ok().flatten().map(arr).ok_or_else(missing)?;
        Ok((q, n))
    };
    let (sa, sb) = (skin(a, "Left", at)?, skin(b, "Right", -at)?);
    // above 0 where the skins fall away from each other (an outside corner)
    let turn = dot(sa.1, m) - dot(sb.1, m);
    let points: Vec<[f64; 3]> = region
        .outer
        .segs
        .iter()
        .flat_map(|seg| (0..=STEPS).map(move |k| seg.point_at(f64::from(k) / f64::from(STEPS))))
        .map(|v| add(p, add(scale(m, v.x), scale(u, v.y))))
        .collect();
    let over = |x: [f64; 3]| {
        let (ha, hb) = (dot(sub(x, sa.0), sa.1), dot(sub(x, sb.0), sb.1));
        if turn > 0.0 { ha.max(hb) } else { ha.min(hb) }
    };
    // (a hair more, so that no fall starts on the bead's own top)
    let high = points.iter().map(|&x| over(x)).fold(0.0, f64::max) + END_IN;
    let reach = points.iter().map(|&x| dot(sub(x, p), sub(x, p)).sqrt()).fold(0.0, f64::max) + 1.0;
    let tool = |(q, n): ([f64; 3], [f64; 3])| {
        let (q, out, reach) = rim.map_or((q, out, reach), |rim| rim.over(q, n, reach));
        end_tool(end, [high.min(long), high], [q, out, unit(cross(n, out)), n], [0.0; 2], reach)
    };
    if turn.abs() <= OBLIQUE {
        return Ok(vec![tool(sa)?]);
    }
    let both = [tool(sa)?, tool(sb)?];
    if turn > 0.0 { Ok(both.into()) } else { Ok(boolean(&both[0], &both[1], BoolOp::Intersect)?.into_iter().collect()) }
}

/// Whether another of the cut face's edges `picked` meets `path` at its first and its last end.
fn goes_on([(a, fa), (b, fb)]: [(&Body, usize); 2], path: &[Vec<[f64; 3]>], picked: &[[f64; 3]]) -> [bool; 2] {
    let Some((n, gap)) = normal(a, fa).zip(mitre_gap(a, fa, b, fb)) else { return [false; 2] };
    let ends = |pts: &[[f64; 3]]| [pts[0], pts[pts.len() - 1]];
    let meets = |e: &CutEdge, p: [f64; 3]| ends(&e.pts).iter().any(|&q| near(p, q));
    // (a seam ends short of its edge's end where the other part is narrower)
    let along = |e: &CutEdge| path.iter().any(|run| ends(run).iter().all(|&p| on_run(&e.pts, p).is_some()));
    let held = |e: &CutEdge| picked.iter().any(|&q| a.closest_to_point(&[], &[e.edge], q).ok().flatten().is_some_and(|c| c.distance <= gap + TOUCH));
    let others: Vec<CutEdge> = outline(cut_edges(a, fa, n)).into_iter().filter(|e| !along(e) && held(e)).collect();
    let on = |p: Option<&[f64; 3]>| p.is_some_and(|&p| others.iter().any(|e| meets(e, p)));
    [on(path.first().and_then(|run| run.first())), on(path.last().and_then(|run| run.last()))]
}
