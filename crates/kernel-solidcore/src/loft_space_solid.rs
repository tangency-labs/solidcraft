//! A solid loft through closed loops of 3D sketch curves that need not be flat (#32026), planar
//! profiles beside them.
//!
//! The walls are Surface Loft's through the same sections (`surfaces::lofted_sheet_space`): the
//! sections' own exact curves, paired by the one matcher closed sections have. Each end is closed
//! over the walls' own free edges by Patch's methods (`fill::patch_edge_loop`): the exact plane where
//! the loop is flat, else the smooth surface through it, proved to run along the loop within its
//! edges' tolerance. Where one surface follows the loop, it is told by the loop alone, so two lofts that
//! end on one loop share it and fit there (#42375); [`loft_space_solid`] says where not. Walls and caps
//! are sewn along the edges they share.
//! Nothing here computes geometry: it puts those steps in order, and checks what they made as a
//! solid before it hands it on.

use cad_geom::space_section::section_frame;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::brep::{Brep, Edge, Surface};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::distance::Members;
use crate::surfaces::{SEWN_ACROSS, SpaceLoftSection, lofted_sheet_space, sheet_of, space_loft_section_closed};
use crate::{KernelError, Result, record};

/// How far apart (mm) the two ends must stay: ten times the finest tolerance a body has, as far
/// as faces are sewn across.
const ENDS_APART: f64 = 1e-5;

/// At how many planes between each two sections, and before the first and past the last as far as
/// the solid reaches there, it is cut to see that its walls and ends do not cross; fewer where it
/// has many faces ([`crate::validity::passes_through_itself`]).
const CUTS: u32 = 24;

/// What to do instead, said after an end that could not be closed: only a flat loop is closed
/// without a surface fitted through it.
const INSTEAD: &str = "make that loop flat, or end the loft on a flat section there";

/// A solid loft, what each section's segments are, and its loose ends ([`loft_space_solid`]).
pub type LoftedSolid = (Body, Vec<Vec<usize>>, Vec<(usize, f64)>);

/// The solid lofted through `sections`, all closed: 3D sketch loops that need not be flat, and
/// planar profiles. `joins[s]` says which pieces of a planar section `s` come from the sketch
/// curve of the piece before them; the pieces of one curve of a 3D loop are one curve always.
/// `homogeneous_spacing` as [`crate::LoftShape::homogeneous_spacing`].
///
/// Its faces' history: the caps [`crate::history::FaceOrigin::Cap`], the walls the section
/// segments they are skinned from, numbered section after section. The second value says for each
/// section what those segments are: a planar section's own segments, a 3D loop's drawn curves by
/// their place in its path. The third names the ends that could only be fitted loosely: the section's
/// place and how far (mm) the end lies off its loop there, more than the fit's own tolerance.
///
/// Two lofts that end on one loop have one surface there where it is flat or one height field follows it.
/// Over any other loop (one too steep for that) the end is made of patches between the walls' own edges,
/// so the two fit only if both cut the loop into the same edges. The answer does not say which it was.
///
/// # Errors
/// [`KernelError::Invalid`] for fewer than 2 or more than 50 sections, one that is open, has no
/// curves or encloses no area, and ends that meet or pass through each other;
/// [`KernelError::Failed`] where an end cannot be closed (the section is named), two corners of the walls,
/// or two of their edges that share none, are nearer than the ends are sewn across, or the solid would pass
/// through itself; [`KernelError::Stopped`] where the work was stopped, whichever step it was at; else the
/// walls' own refusals ([`crate::loft_sheet_space_with_rails`]).
pub fn loft_space_solid(sections: &[SpaceLoftSection], joins: &[Vec<bool>], homogeneous_spacing: bool) -> Result<LoftedSolid> {
    solid_through(sections, joins, homogeneous_spacing).map_err(|e| match e {
        e @ KernelError::Stopped(_) => e,
        // a step that was stopped may say only that it failed, which is no answer about the loft
        _ if crate::watch::stopped() => KernelError::Stopped("loft: cancelled".into()),
        e => e,
    })
}

/// [`loft_space_solid`], step by step.
fn solid_through(sections: &[SpaceLoftSection], joins: &[Vec<bool>], homogeneous_spacing: bool) -> Result<LoftedSolid> {
    if let Some(k) = sections.iter().position(|s| !space_loft_section_closed(s)) {
        return Err(KernelError::Invalid(format!("loft section {} is not closed: a solid loft takes closed loops", k + 1)));
    }
    // No rails: the fit says nothing. Closed sections: nor does how open halves are matched.
    let (walls, numbers) = lofted_sheet_space(sections, Some(joins), &[], crate::RailFit::Scale, true, homogeneous_spacing, false)?;
    let [first, last] = ends_of(&walls, sections)?;
    let (start, start_off) = closed_end(&walls, &first, 1)?;
    let (end, end_off) = closed_end(&walls, &last, sections.len())?;
    let caps = [start, end];
    let last = sections.len().saturating_sub(1);
    let loose = [(0, start_off), (last, end_off)].into_iter().filter_map(|(k, off)| Some((k, off?))).collect();
    if meet(&caps)? {
        return Err(KernelError::Invalid(format!(
            "the loft's two ends, over sections 1 and {}, meet or pass through each other: move the sections apart",
            sections.len()
        )));
    }
    kept_apart(&walls, &caps)?;
    let solid = sewn(walls, caps)?;
    sound(&solid, sections)?;
    Ok((solid, numbers, loose))
}

/// The free edges of `walls` at the first section and at the last: the loop nearer the point the
/// first section starts at, then the other one.
fn ends_of(walls: &Body, sections: &[SpaceLoftSection]) -> Result<[Vec<usize>; 2]> {
    let record = crate::native::brep_record(walls)?;
    let free: Vec<u32> = (0u32..).zip(&record.edges).filter(|(_, e)| e.uses.len() == 1).map(|(k, _)| k).collect();
    let loops: Vec<Vec<usize>> = crate::repair::loops_of(&record, &free).into_iter().map(|l| l.into_iter().map(|e| e as usize).collect()).collect();
    let Ok([a, b]) = <[Vec<usize>; 2]>::try_from(loops) else {
        return Err(KernelError::Invalid("the loft's walls do not end in two separate loops: its first and last sections must not touch".into()));
    };
    let start = sections.first().map(start_of).transpose()?.flatten().ok_or_else(|| KernelError::Invalid("a loft section has no curves".into()))?;
    let near = |edges: &[usize]| -> Result<f64> {
        let mut least = f64::INFINITY;
        for e in edges {
            if let Some(d) = crate::curvature_comb::edge_distance(walls, *e, start)? {
                least = least.min(d);
            }
        }
        Ok(least)
    };
    let (to_a, to_b) = (near(&a)?, near(&b)?);
    if to_a < to_b {
        Ok([a, b])
    } else if to_b < to_a {
        Ok([b, a])
    } else {
        Err(KernelError::Failed("the loft's two ends cannot be told apart".into()))
    }
}

/// Where a section's first curve starts, in space.
fn start_of(section: &SpaceLoftSection) -> Result<Option<Vec3>> {
    Ok(match section {
        SpaceLoftSection::Planar { plane, segs } => segs.first().map(|s| plane.to_world(s.start())),
        SpaceLoftSection::Space(path) => crate::point_path::path_segs_by_piece(path)?.first().map(|(s, _)| s.start()),
    })
}

/// The face over the free edges `edges` of `walls`, the end at section `section` (from 1), and how far
/// off them it is where it could only be fitted loosely ([`crate::fill::patch_edge_loop`]).
fn closed_end(walls: &Body, edges: &[usize], section: usize) -> Result<(Body, Option<f64>)> {
    let unclosed = |why: &str| {
        KernelError::Failed(format!("the loft's end over section {section} could not be closed, whose loop is not flat ({why}): {INSTEAD}"))
    };
    let (cap, off) = crate::fill::patch_edge_loop(walls, edges).map_err(|e| match e {
        // work that was stopped, or a fault of the kernel's own, says nothing about the loop
        e @ (KernelError::Stopped(_) | KernelError::Internal(_)) => e,
        e => unclosed(&e.failed_words().unwrap_or_else(|| e.to_string())),
    })?;
    let faces = cap.smlib()?;
    if !holds_its_edges(cap.record(), &faces)? {
        return Err(unclosed("the surface fitted through it is not proved to run along it all the way"));
    }
    Ok((cap, off))
}

/// Whether each edge of `record`, whose body `faces` is, is proved to lie within the edge's own
/// tolerance of every curved face beside it, over its whole length. The fit accepts an end by its
/// distance from the loop at sample points, and the kernel's check of a body measures an edge at
/// sample points too; this bound is enclosed, so it holds between them
/// ([`solidcraft_smlib::Brep::curve_face_gap_bound`]). A plane is made only for a loop that is
/// certainly flat. A stop is heeded between two edges.
pub(crate) fn holds_its_edges(record: &Brep, faces: &solidcraft_smlib::Brep) -> Result<bool> {
    let fail = |e| crate::smlib_error("the gap between a loft's end and its edges", e);
    for edge in &record.edges {
        if crate::watch::stopped() {
            return Err(KernelError::Stopped("loft: cancelled".into()));
        }
        let curved = |f: u32| !matches!(record.faces.get(f as usize).map(|f| &f.surface), Some(Surface::Plane { .. }));
        let beside: Vec<usize> = edge.uses.iter().filter(|u| curved(u.face)).map(|u| u.face as usize).collect();
        if beside.is_empty() {
            continue;
        }
        let Some(curve) = crate::boundary_network::as_spline(edge.parameters().clone(), edge.interval) else { return Ok(false) };
        let (within, floor) = (edge.tolerance, 0.01 * edge.tolerance);
        let held = |gap: Option<f64>| gap.is_some_and(|gap| gap <= within);
        for f in beside {
            // A face that turns back over its own side draws the nearest points off that side: the
            // edge is then measured along the side itself.
            if !held(faces.curve_face_gap_bound(&curve, edge.interval, f, floor).map_err(fail)?)
                && !held(faces.curve_face_side_gap_bound(&curve, edge.interval, f, floor).map_err(fail)?)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the two caps touch or pass through each other.
fn meet(caps: &[Body; 2]) -> Result<bool> {
    let all = |b: &Body| -> Vec<usize> { (0..b.face_count()).collect() };
    let [a, b] = caps;
    let apart = crate::distance::faces_closest(a, &all(a), b, &all(b))?.is_some_and(|d| d.distance > ENDS_APART);
    Ok(!apart)
}

/// Refuses walls two parts of whose edges are as near each other as the sewing joins, but for edges that
/// meet at a corner. It glues two vertices that are nearer than the distance it sews across ([`SEWN_ACROSS`]
/// times the largest tolerance of the walls and caps), or than their own tolerances together, whether an
/// edge joins them or not, and splits an edge near a vertex to join them there. A cap's corners and edges
/// lie on the walls', so none moves and the distance itself is enough. It grows with the gap of a loosely
/// fitted end and holds for the whole body, so the two parts may be at the other end, the ends of a small
/// round in the loop, or face each other across a slot: the fit sees none of these.
///
/// Two corners are compared first, to say so. A corner near an edge that does not end there is found by
/// the other edges at it: one of them, the one between the sections if no other, does not meet that edge.
/// A closed edge has one corner, and has to reach as far from it; that it comes back near that corner
/// farther round is not looked for.
fn kept_apart(walls: &Body, caps: &[Body; 2]) -> Result<()> {
    let records = || std::iter::once(walls).chain(caps).map(Body::record);
    let tolerance = records().map(|r| r.tolerance).fold(0.0, f64::max);
    let of_corners = records().flat_map(|r| &r.vertices).map(|v| v.tolerance).fold(0.0, f64::max);
    let joined = f64::max(SEWN_ACROSS * tolerance, 2.0 * of_corners);
    let record = walls.record();
    let mut nearest = nearest_two(record.vertices.iter().map(|v| Vec3::from(v.point)).collect());
    for edge in record.edges.iter().filter(|e| e.vertices[0] == e.vertices[1]) {
        let reach = reach(edge).ok_or_else(|| KernelError::Failed("an edge of the loft's walls does not evaluate".into()))?;
        nearest = nearest.min(reach);
    }
    let enough = joined * (1.0 + 1e-6);
    if nearest <= enough {
        return Err(KernelError::Failed(format!(
            "the loft has two corners only {nearest:.4} mm apart, and its ends can only be joined to its walls where corners are more than {joined:.4} mm apart: move those corners apart or make them one, or make the loops at the loft's two ends flatter"
        )));
    }
    match nearest_edges(walls, enough)? {
        Some(d) if d <= enough => Err(KernelError::Failed(format!(
            "the loft has a corner or side only {d:.4} mm from another side it does not meet, and its ends can only be joined to its walls where these are more than {joined:.4} mm apart: move them apart or let them meet at a corner, or make the loops at the loft's two ends flatter"
        ))),
        _ => Ok(()),
    }
}

/// The least distance between two edges of `walls` that share no corner, on their exact curves
/// ([`crate::distance::edges_closest`]). Only edges whose boxes, which hold them, are within `reach` of
/// each other are measured: `None` where none are, so that no two are as near as that.
fn nearest_edges(walls: &Body, reach: f64) -> Result<Option<f64>> {
    let edges = &walls.record().edges;
    let boxes: Vec<_> = edges.iter().map(crate::intersection::edge_box).collect();
    let mut least: Option<f64> = None;
    for (i, (edge, hold)) in edges.iter().zip(&boxes).enumerate() {
        if crate::watch::stopped() {
            return Err(KernelError::Stopped("loft: cancelled".into()));
        }
        // Twice the reach: room for rounding. An edge without a box may be anywhere.
        let apart = |other: &Option<_>| hold.zip(*other).is_some_and(|(a, b)| crate::body::shell_groups::boxes_separate(a, b, 2.0 * reach));
        let others = edges.iter().zip(&boxes).enumerate().skip(i + 1);
        let near: Vec<usize> =
            others.filter(|(_, (e, held))| e.vertices.iter().all(|v| !edge.vertices.contains(v)) && !apart(held)).map(|(k, _)| k).collect();
        if near.is_empty() {
            continue;
        }
        let found = crate::distance::edges_closest(walls, &[i], walls, Members::Edges(&near))?
            .ok_or_else(|| KernelError::Failed("the loft's walls have no exact edges to measure".into()))?;
        least = Some(least.map_or(found.distance, |d| d.min(found.distance)));
    }
    Ok(least)
}

/// The least distance between two of `points`; infinite for fewer than two.
pub(crate) fn nearest_two(mut points: Vec<Vec3>) -> f64 {
    points.sort_by(|p, q| p.x.total_cmp(&q.x));
    let mut least = f64::INFINITY;
    for (k, p) in points.iter().enumerate() {
        // Those after it, until they are too far along x alone.
        for q in points.iter().skip(k + 1) {
            if q.x - p.x >= least {
                break;
            }
            least = least.min(p.dist(*q));
        }
    }
    least
}

/// How far the closed `edge` gets from its start, at eight places round it.
fn reach(edge: &Edge) -> Option<f64> {
    let curve = ExactCurve::new(edge.parameters()).ok()?;
    let [a, z] = edge.interval;
    let start = curve.point(a)?;
    (1..8u32).try_fold(0.0, |far, k| Some(f64::max(far, curve.point(a + (z - a) * f64::from(k) / 8.0)?.dist(start))))
}

/// The walls and the two caps sewn along the edges they share, each wall with the history it has
/// and each cap named an end.
fn sewn(walls: Body, [first, last]: [Body; 2]) -> Result<Body> {
    let sides = walls.history().map(|h| h.faces.clone()).ok_or_else(|| KernelError::Failed("the loft's walls can't be told apart".into()))?;
    let cap = |b: &Body, end: bool| (b.record().clone(), vec![record::cap(end); b.face_count()]);
    let pieces = vec![(walls.record().clone(), sides), cap(&first, false), cap(&last, true)];
    sheet_of(pieces, true, &[])
}

/// Refuses a loft that is no sound solid: not closed, of no volume, or passing through itself.
fn sound(solid: &Body, sections: &[SpaceLoftSection]) -> Result<()> {
    let faults = solid.validity();
    if crate::watch::stopped() {
        return Err(KernelError::Stopped("loft: cancelled".into()));
    }
    if solid.is_surface() || !faults.is_empty() {
        let why = if faults.is_empty() { "its walls and ends leave a gap".to_string() } else { faults.join("; ") };
        return Err(KernelError::Failed(format!("the loft does not close into a solid ({why}): make the loops at its two ends flat")));
    }
    let planes = sections.iter().map(plane_of).collect::<Result<Vec<Plane>>>()?;
    if crate::validity::passes_through_itself(solid, &planes, CUTS)? {
        return Err(KernelError::Failed(
            "the loft would pass through itself: move its sections apart, or draw them more alike or flatter so that its walls do not cross each other or an end"
                .into(),
        ));
    }
    Ok(())
}

/// The plane a section lies in, or its mean plane.
fn plane_of(section: &SpaceLoftSection) -> Result<Plane> {
    match section {
        SpaceLoftSection::Planar { plane, .. } => Ok(*plane),
        SpaceLoftSection::Space(path) => {
            let spans: Vec<crate::PathSeg> = crate::point_path::path_segs_by_piece(path)?.iter().map(|(s, _)| *s).collect();
            section_frame(&spans).ok_or_else(|| KernelError::Invalid("a loft section encloses no area".into()))
        }
    }
}
