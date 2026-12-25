//! A closed cavity that touched the deleted faces at a point (a ball under a pocket whose top
//! touches the pocket's floor, #39627) hangs on them alone: it is in one shell with the outside of
//! the body, joined to it by the point they share. The heals close the gap and leave every other
//! face in the shell it was in, so with the deleted faces gone the cavity's faces would stay in a
//! shell they have no connection to. The volume is right then, but Shell leaves out the wall
//! round the cavity, and SMLib's check refuses the body for the next chamfer. Here such a cavity
//! gets the shell and the region of its own that it has where it was cut clear of every face.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Loop, OrientedFace, Region, Shell};

use crate::body::Body;
use crate::{KernelError, PointClass, Result};

use super::{face_in_words, fail, stopped};

/// `healed`, made from `input` by deleting faces, with every cavity that hung on the deleted faces
/// alone in a shell of its own. Its history stays over `[input]`. A body whose shells are all in
/// one piece comes back as it is. A cavity that the heal left outside the material (it was in the
/// boss that went) is refused, naming its face: nothing is left there for it to be a cavity of.
pub(super) fn parted(input: &Body, healed: Body) -> Result<Body> {
    let shells = healed.record().shells.len();
    let mut rec: Option<Brep> = None;
    for s in 0..shells {
        let now = rec.as_ref().unwrap_or_else(|| healed.record());
        if let Some(next) = part_shell(&healed, now, s)? {
            rec = Some(next);
        }
    }
    let Some(rec) = rec else { return Ok(healed) };
    let part = rec.canonical().map_err(|e| fail(format!("a cavity beside the deleted faces: {e}")))?;
    let counts = crate::record::counts(&[&healed]);
    let history = crate::history::of_part(&part, &counts);
    let made = Body::from_record(part.brep)?.with_history_counts(history, &counts)?;
    Ok(crate::record::after(made, &healed, &crate::record::counts(&[input]))
        .inherit_split_lines(&[&healed])
        .inherit_regularization_protection(&healed))
}

/// One closed surface of a cavity: its faces as the shell uses them, and what it holds as a solid.
struct Surrounded {
    faces: Vec<OrientedFace>,
    hollow: Body,
}

/// `rec` with the cavities of shell `s` that nothing joins to the rest of it in shells of their
/// own; `None` where there is none. `rec` numbers its faces as `healed` does.
fn part_shell(healed: &Body, rec: &Brep, s: usize) -> Result<Option<Brep>> {
    let Some(Shell::Faces { faces, wires }) = rec.shells.get(s) else { return Ok(None) };
    let hung = groups(faces, |f| vertices_of(rec, f));
    if hung.len() < 2 || !wires.is_empty() {
        return Ok(None);
    }
    let Ok(at) = u32::try_from(s) else { return Ok(None) };
    // A closed shell has material on one side and space on the other: a void or the outside.
    let side =
        |material: bool| rec.regions.iter().enumerate().position(|(r, region)| (r > 0 && !region.void) == material && region.shells.contains(&at));
    let (Some(material), Some(space)) = (side(true), side(false)) else { return Ok(None) };
    let is_outside = rec.regions.get(material).is_some_and(|r| r.shells.first() == Some(&at));

    let mut cavities: Vec<Option<Vec<Surrounded>>> = Vec::with_capacity(hung.len());
    for group in &hung {
        cavities.push(surrounded(rec, group)?);
    }
    // The group that stays: the outside of the material, or in a void's shell the first cavity.
    let stays = if is_outside { cavities.iter().position(Option::is_none) } else { Some(0) };
    let bounds = cavities.iter().filter(|c| c.is_none()).count();
    let Some(stays) = stays.filter(|_| bounds == usize::from(is_outside)) else { return Ok(None) };
    let Some(staying) = hung.get(stays) else { return Ok(None) };

    // Each cavity has the material round it: inside the outside, and in no other cavity.
    let outside = if is_outside { Some(solid(rec, staying, false)?) } else { None };
    for (k, group) in hung.iter().enumerate() {
        let corners = corners_of(rec, group);
        let mut out = match &outside {
            Some(outside) if k != stays => any_is(outside, &corners, PointClass::Outside)?,
            _ => false,
        };
        if !is_outside {
            for other in cavities.iter().enumerate().filter(|(j, _)| *j != k).filter_map(|(_, c)| c.as_ref()).flatten() {
                out = out || any_is(&other.hollow, &corners, PointClass::Inside)?;
            }
        }
        if out {
            return Err(left_outside(healed, rec, group));
        }
    }

    let mut next = rec.clone();
    if let Some(shell) = next.shells.get_mut(s) {
        *shell = Shell::Faces { faces: staying.clone(), wires: Vec::new() };
    }
    for (_, group) in cavities.into_iter().enumerate().filter(|(k, _)| *k != stays) {
        // Cavities that touch each other at a point have a corner each there, as when each is cut.
        let mut taken: BTreeSet<u32> = BTreeSet::new();
        for Surrounded { faces, hollow } in group.into_iter().flatten() {
            own_corners(&mut next, &faces, &mut taken)?;
            let new = u32::try_from(next.shells.len()).map_err(|_| fail("too many shells"))?;
            // Material floating in the cavity is in the cavity's region now.
            let mut shells = vec![new];
            for t in next.regions.get(space).map(|r| r.shells.clone()).unwrap_or_default() {
                if t != at
                    && let Some(Shell::Faces { faces: floating, .. }) = rec.shells.get(t as usize)
                    && any_is(&hollow, &corners_of(rec, floating), PointClass::Inside)?
                {
                    shells.push(t);
                }
            }
            if let Some(region) = next.regions.get_mut(space) {
                region.shells.retain(|t| !shells.contains(t));
            }
            if let Some(region) = next.regions.get_mut(material) {
                region.shells.push(new);
            }
            next.regions.push(Region { shells, void: true });
            next.shells.push(Shell::Faces { faces, wires: Vec::new() });
        }
    }
    Ok(Some(next))
}

/// The refusal of a delete that leaves the cavity of `faces` outside the material.
fn left_outside(healed: &Body, rec: &Brep, faces: &[OrientedFace]) -> KernelError {
    let face = faces.first().map_or(0, |f| f.face as usize);
    let named = face_in_words(rec, face, crate::surface_untrim::face_point(healed, face).ok());
    fail(format!("{named} belongs to a cavity that touches the deleted faces and would be left outside the part. Select the cavity's faces too"))
}

/// `faces` as the closed surfaces of a cavity, each the faces joined across edges, when each faces
/// into a hollow; `None` where one does not. Turned over, a cavity's surface is a sound solid that
/// faces out, which `check_solid` proves, and the outside of a body is none.
fn surrounded(rec: &Brep, faces: &[OrientedFace]) -> Result<Option<Vec<Surrounded>>> {
    let mut out = Vec::new();
    for faces in groups(faces, |f| crate::offset::face_edges(rec, f)) {
        let hollow = solid(rec, &faces, true)?;
        let sound = hollow.ops_body().is_some_and(|form| form.0.check_solid().is_ok());
        if stopped() {
            return Err(crate::watch::cancelled_error("Delete Face"));
        }
        if !sound {
            return Ok(None);
        }
        out.push(Surrounded { faces, hollow });
    }
    Ok(Some(out))
}

/// The solid that the closed surface `faces` of `rec` bounds, each face turned over (`turned`) or
/// as it is used.
fn solid(rec: &Brep, faces: &[OrientedFace], turned: bool) -> Result<Body> {
    let mut one = rec.clone();
    for f in faces {
        drop_vertex_loops(&mut one, f.face);
    }
    let faces = faces.iter().map(|f| OrientedFace { face: f.face, forward: f.forward != turned }).collect();
    let both_sides = Region { shells: vec![0], void: false };
    one.regions = vec![both_sides.clone(), both_sides];
    one.shells = vec![Shell::Faces { faces, wires: Vec::new() }];
    let part = one.canonical().map_err(|e| fail(format!("a cavity beside the deleted faces: {e}")))?;
    Body::from_record(part.brep)
}

/// Give the cavity surface `faces` corners of its own, none of them in `taken` (the corners of
/// those before it, which its own join), and drop the points where its faces touched others.
fn own_corners(rec: &mut Brep, faces: &[OrientedFace], taken: &mut BTreeSet<u32>) -> Result<()> {
    let edges: BTreeSet<u32> = faces.iter().flat_map(|f| crate::offset::face_edges(rec, f.face as usize)).collect();
    let mut copies: BTreeMap<u32, u32> = BTreeMap::new();
    for e in &edges {
        let Some(ends) = rec.edges.get(*e as usize).map(|e| e.vertices) else { continue };
        for v in ends {
            if taken.contains(&v)
                && !copies.contains_key(&v)
                && let Some(corner) = rec.vertices.get(v as usize).cloned()
            {
                copies.insert(v, u32::try_from(rec.vertices.len()).map_err(|_| fail("too many corners"))?);
                rec.vertices.push(corner);
            }
        }
    }
    for e in &edges {
        if let Some(edge) = rec.edges.get_mut(*e as usize) {
            edge.vertices = edge.vertices.map(|v| copies.get(&v).copied().unwrap_or(v));
            taken.extend(edge.vertices);
        }
    }
    for f in faces {
        drop_vertex_loops(rec, f.face);
    }
    Ok(())
}

/// Drop the vertex loops of face `f`: each is only a point where another face touched it.
fn drop_vertex_loops(rec: &mut Brep, f: u32) {
    if let Some(face) = rec.faces.get_mut(f as usize) {
        face.loops.retain(|l| matches!(l, Loop::Edges { .. }));
    }
}

/// Whether one of `points` is `class` of `solid`.
fn any_is(solid: &Body, points: &[Vec3], class: PointClass) -> Result<bool> {
    Ok(solid.classify_points(points)?.contains(&class))
}

/// The ends of face `f`'s edges, and the points where it touches another face.
fn vertices_of(rec: &Brep, f: usize) -> Vec<u32> {
    let ends = crate::offset::face_edges(rec, f).into_iter().filter_map(|e| rec.edges.get(e as usize)).flat_map(|e| e.vertices);
    let touches = rec.faces.get(f).into_iter().flat_map(|face| &face.loops).filter_map(|l| match l {
        Loop::Vertex { vertex } => Some(*vertex),
        Loop::Edges { .. } => None,
    });
    ends.chain(touches).collect()
}

/// Where the corners of `faces` are.
fn corners_of(rec: &Brep, faces: &[OrientedFace]) -> Vec<Vec3> {
    let corners: BTreeSet<u32> = faces.iter().flat_map(|f| vertices_of(rec, f.face as usize)).collect();
    corners.into_iter().filter_map(|v| rec.vertices.get(v as usize)).map(|v| Vec3::from(v.point)).collect()
}

/// `faces` in groups, two faces that hold (`holds`) one item in one group, in their order.
fn groups(faces: &[OrientedFace], holds: impl Fn(usize) -> Vec<u32>) -> Vec<Vec<OrientedFace>> {
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    let mut first: BTreeMap<u32, usize> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() {
        for item in holds(f.face as usize) {
            let j = *first.entry(item).or_insert(i);
            // the lower root stays, so the groups come in the order of their first faces
            let (a, b) = (crate::heal::find(&mut parent, i), crate::heal::find(&mut parent, j));
            if let Some(p) = parent.get_mut(a.max(b)) {
                *p = a.min(b);
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<OrientedFace>> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() {
        out.entry(crate::heal::find(&mut parent, i)).or_default().push(*f);
    }
    out.into_values().collect()
}
