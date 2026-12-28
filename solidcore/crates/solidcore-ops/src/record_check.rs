//! The checks a record passes before the kernel takes it: the record's structural validation
//! ([`Brep::validate`], [`Brep::validate_built`]) and then the kernel's checks of every edge's
//! and face's geometric records ([`solidcore::eval::check`]: frames orthonormal, planes that span
//! two directions, placed revolutions about a unit axis under a non-singular placement).

use solidcore::eval::check as k;
use solidcore_record::brep::{Brep, Curve, Frame, Invalid, Result, Surface};

/// [`Brep::validate`] (a record from outside the kernel), then [`geometry`].
///
/// # Errors
/// The first check the record fails.
pub fn validate(b: &Brep) -> Result<()> {
    b.validate()?;
    geometry(b)
}

/// [`Brep::validate_file`] for a file of `file_bytes`, then [`geometry`].
///
/// # Errors
/// The first check the record fails, as text. Past the file's item cap the message says the
/// file is valid but too large and names the count and the cap. A geometric record the kernel
/// refuses is that error's message (`to_string`).
pub fn validate_file(b: &Brep, file_bytes: u64) -> std::result::Result<(), String> {
    b.validate_file(file_bytes)?;
    geometry(b).map_err(|e| e.to_string())
}

/// [`Brep::validate_built`] (a record the kernel built), then [`geometry`].
///
/// # Errors
/// The first check the record fails.
pub fn validate_built(b: &Brep) -> Result<()> {
    b.validate_built()?;
    geometry(b)
}

/// Whether every use's pcurve is given over all of its edge's interval, so that it can be read
/// at each of the edge's parameters.
#[must_use]
pub fn pcurves_cover_edges(b: &Brep) -> bool {
    use solidcore_record::brep::Loop;
    let uses = b.faces.iter().flat_map(|f| &f.loops).flat_map(|l| match l {
        Loop::Edges { edges } => edges.as_slice(),
        Loop::Vertex { .. } => &[],
    });
    uses.into_iter().all(|u| {
        let edge = b.edges.get(u.edge as usize).map(|e| e.interval);
        edge.zip(u.pcurve.interval())
            .is_some_and(|([a, z], [lo, hi])| lo <= a && a < z && z <= hi)
    })
}

/// Every edge's and face's geometric records ([`curve`], [`surface`]). Call on a record its
/// structural validation accepted.
///
/// # Errors
/// The first geometric record the kernel refuses.
pub fn geometry(b: &Brep) -> Result<()> {
    for e in &b.edges {
        curve(&e.curve)?;
        if let Some(n) = e.nurbs.as_deref() {
            curve(n)?;
        }
    }
    for f in &b.faces {
        // (a blend's label is its definition, which its structural validation checks and the
        // kernel certifies its net against when the face is built; its geometry is its form)
        if !matches!(f.surface, Surface::Blend { .. } | Surface::Sweep { .. }) {
            surface(&f.surface)?;
        }
        if let Some(n) = f.nurbs.as_deref() {
            surface(n)?;
        }
    }
    Ok(())
}

/// A frame's axes are unit and perpendicular, to 1e-8 ([`solidcore::eval::check::frame`]).
///
/// # Errors
/// They are not.
pub fn frame(f: &Frame) -> Result<()> {
    k::frame(&solidcore_convert::frame(f)).map_err(Invalid)
}

/// A curve's geometric records ([`solidcore::eval::check::curve`]). Call on a curve its
/// structural validation accepted.
///
/// # Errors
/// The record the kernel refuses.
pub fn curve(c: &Curve) -> Result<()> {
    k::curve(&solidcore_convert::curve(c)?).map_err(Invalid)
}

/// A surface's geometric records ([`solidcore::eval::check::surface`]). Call on a surface its
/// structural validation accepted.
///
/// # Errors
/// The record the kernel refuses.
pub fn surface(s: &Surface) -> Result<()> {
    k::surface(&solidcore_convert::surface(s)?).map_err(Invalid)
}

pub use solidcore::eval::agreement::{Mismatch, Problem, Record, AREA_SAMPLES};

/// Two faces of a sheet that face different ways: the first edge (in record order) between two
/// faces of open shells that both run along it the same way in their sides' walks, ascending.
/// Neighbours facing one way run along the edge they share in opposite directions; a face's walk
/// is its loops' order about the side its shell uses it by (`forward`), so a use runs along its
/// edge when it does in the loop (`!upper`) and the face is used forward, or neither. `None`
/// where every pair of open-shell neighbours faces one way. An edge with other than two uses, or
/// both on one face (a seam), says nothing.
#[must_use]
pub fn faces_facing_apart(b: &Brep) -> Option<[u32; 2]> {
    use solidcore_record::brep::Shell;
    let mut side: Vec<Option<bool>> = vec![None; b.faces.len()];
    for (i, shell) in b.shells.iter().enumerate() {
        let Shell::Faces { faces, .. } = shell else {
            continue;
        };
        let listed = b
            .regions
            .iter()
            .filter(|g| g.shells.iter().any(|&x| x as usize == i))
            .count();
        if listed != 1 {
            continue;
        }
        for f in faces {
            if let Some(slot) = side.get_mut(f.face as usize) {
                slot.get_or_insert(f.forward);
            }
        }
    }
    let along = |u: &solidcore_record::brep::EdgeUseRef| {
        side.get(u.face as usize)
            .copied()
            .flatten()
            .map(|forward| u.upper != forward)
    };
    b.edges.iter().find_map(|e| match e.uses.as_slice() {
        [x, y] if x.face != y.face => {
            let (a, z) = (along(x)?, along(y)?);
            (a == z).then(|| [x.face.min(y.face), x.face.max(y.face)])
        }
        _ => None,
    })
}

/// A vertex where two parts of the record meet that no edge joins: faces that share an edge are one
/// part, and the vertex is on edges of two of them (a shell can be joined at a vertex alone). The
/// lowest such vertex, `None` where the parts are clear of one another or there is only one. It goes
/// by the record's topology only: two vertices in one place are two.
#[must_use]
pub fn parts_meeting_at_a_vertex(b: &Brep) -> Option<u32> {
    parts_among(b, |_| true).0
}

/// `edges` (by index) grouped by the part of the faces `faces` each is on, where two of those parts
/// meet at a vertex alone ([`parts_meeting_at_a_vertex`], of a sheet of `faces`): the groups by
/// their parts' lowest faces, and each group's edges in the order given. `None` where no two parts
/// meet so, where all the edges are on one part, or where one of them is on none or on two.
#[must_use]
pub fn edges_by_touching_part(
    b: &Brep,
    faces: &[usize],
    edges: &[usize],
) -> Option<Vec<Vec<usize>>> {
    let (meeting, mut parent) = parts_among(b, |f| faces.contains(&f));
    meeting?;
    let mut groups = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for &e in edges {
        let mut on = b.edges.get(e)?.uses.iter().map(|u| u.face as usize);
        let face = on.find(|f| faces.contains(f))?;
        if on.any(|f| faces.contains(&f)) {
            return None;
        }
        groups
            .entry(crate::prism::root(&mut parent, face))
            .or_default()
            .push(e);
    }
    (groups.len() > 1).then(|| groups.into_values().collect())
}

/// [`parts_meeting_at_a_vertex`] of the faces `of` takes alone, with each face's part: a forest
/// for [`crate::prism::root`].
fn parts_among(b: &Brep, of: impl Fn(usize) -> bool) -> (Option<u32>, Vec<usize>) {
    use crate::prism::root;
    let on = |e: &solidcore_record::brep::Edge| -> Vec<usize> {
        let faces = e.uses.iter().map(|u| u.face as usize);
        faces.filter(|&f| of(f)).collect()
    };
    let mut parent: Vec<usize> = (0..b.faces.len()).collect();
    for edge in &b.edges {
        for pair in on(edge).windows(2) {
            let [u, v] = pair else { continue };
            let (x, y) = (root(&mut parent, *u), root(&mut parent, *v));
            if let Some(slot) = parent.get_mut(x.max(y)) {
                *slot = x.min(y);
            }
        }
    }
    let mut part_at = std::collections::BTreeMap::new();
    let mut meeting = None::<u32>;
    for edge in &b.edges {
        let Some(&face) = on(edge).first() else {
            continue;
        };
        let part = root(&mut parent, face);
        for v in edge.vertices {
            if *part_at.entry(v).or_insert(part) != part {
                meeting = Some(meeting.map_or(v, |least| least.min(v)));
            }
        }
    }
    (meeting, parent)
}

/// The faces of a flat sheet that `patches` would only double: closed by them, it would be a shell
/// of no volume. Each patch is the record edges it runs along. Faces and patches that share an
/// edge are one piece, read from the edges' uses (a record shell can also be joined at a vertex
/// alone); a piece is closed when a patch runs along every edge only one face uses. The faces of a
/// closed piece all in one plane, within the record's tolerance inside the box from `min` to `max`
/// ([`crate::face_surface::same_surface`]; the body's box), are such a sheet: the patches between
/// edges of that plane are taken to lie in it. A patch along some of a sheet's edges, or one that
/// joins it to faces out of its plane, does not double it. Of several sheets the one with the
/// lowest face, its faces ascending; `None` where no patch does so.
///
/// # Errors
/// [`crate::Error::Argument`] for a patch along an edge past the record's; the kernel's for a
/// plane of no normal or a box that is empty or not finite.
pub fn sheet_doubled_by(
    b: &Brep,
    patches: &[Vec<usize>],
    min: [f64; 3],
    max: [f64; 3],
) -> crate::Result<Option<Vec<usize>>> {
    use crate::prism::root;
    // The faces, then the patches, as one union-find whose roots are each piece's lowest index.
    let faces = b.faces.len();
    let mut parent: Vec<usize> = (0..faces + patches.len()).collect();
    let mut along: Vec<Vec<usize>> = vec![Vec::new(); b.edges.len()];
    for (i, edges) in patches.iter().enumerate() {
        for &e in edges {
            let by = along.get_mut(e).ok_or(crate::Error::Argument)?;
            by.push(faces + i);
        }
    }
    for (edge, by) in b.edges.iter().zip(&along) {
        let mut sides = edge
            .uses
            .iter()
            .map(|u| u.face as usize)
            .chain(by.iter().copied());
        let Some(first) = sides.next() else {
            continue;
        };
        for side in sides {
            let (x, y) = (root(&mut parent, first), root(&mut parent, side));
            if let Some(slot) = parent.get_mut(x.max(y)) {
                *slot = x.min(y);
            }
        }
    }
    let mut closed = std::collections::BTreeMap::new();
    for patch in faces..parent.len() {
        closed.insert(root(&mut parent, patch), Vec::new());
    }
    for (edge, by) in b.edges.iter().zip(&along) {
        if let ([open], []) = (edge.uses.as_slice(), by.as_slice()) {
            closed.remove(&root(&mut parent, open.face as usize));
        }
    }
    for f in 0..faces {
        if let Some(piece) = closed.get_mut(&root(&mut parent, f)) {
            piece.push(f);
        }
    }
    for piece in closed.into_values() {
        if in_one_plane(b, &piece, min, max)? {
            return Ok(Some(piece));
        }
    }
    Ok(None)
}

/// Whether `faces` are all planes, and one plane within the record's tolerance inside the box
/// from `min` to `max` ([`crate::face_surface::same_surface`]); not for no faces.
fn in_one_plane(b: &Brep, faces: &[usize], min: [f64; 3], max: [f64; 3]) -> crate::Result<bool> {
    use crate::datum::{face_analytic, Analytic as Datum};
    use crate::face_surface::{same_surface, Analytic};
    let plane = |f: usize| -> crate::Result<Option<Analytic>> {
        let planar = b.faces.get(f).is_some_and(|f| {
            matches!(
                f.surface,
                Surface::Plane { .. } | Surface::PlaneThrough { .. }
            )
        });
        if !planar {
            return Ok(None);
        }
        Ok(match face_analytic(b, f)? {
            Datum::Plane { point, normal } => Some(Analytic::Plane { point, normal }),
            _ => None,
        })
    };
    let Some((&first, rest)) = faces.split_first() else {
        return Ok(false);
    };
    let Some(support) = plane(first)? else {
        return Ok(false);
    };
    for &f in rest {
        let Some(other) = plane(f)? else {
            return Ok(false);
        };
        if !same_surface(support, other, b.tolerance, min, max)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// That the record's geometry agrees with its topology, within its tolerances
/// ([`solidcore::eval::agreement::check`]): each edge's curve meets its vertices, each pcurve lifts
/// onto its edge's curve and continues the use before it, each loop encloses (u, v) area and turns
/// the right way, each vertex loop's vertex lies on its surface. Call on a record its structural
/// validation accepted; a record too deep to convert is refused as unevaluable.
///
/// # Errors
/// The first record that disagrees, and how.
pub fn agreement(b: &Brep) -> std::result::Result<(), Mismatch> {
    with_view(b, solidcore::eval::agreement::check)
}

/// The largest distance [`agreement`] measures between two points of the record that should
/// coincide, and where ([`solidcore::eval::agreement::largest_gap`]): how far the record's
/// geometry strays from its topology, past its tolerances or within them. `Ok(None)` for a record
/// with nothing to measure. Call on a record its structural validation accepted.
///
/// # Errors
/// What [`agreement`] refuses other than a gap past its tolerance.
pub fn largest_gap(b: &Brep) -> std::result::Result<Option<Gap>, Mismatch> {
    with_view(b, solidcore::eval::agreement::largest_gap)
}

pub use solidcore::eval::agreement::Gap;

/// `f` on the record as the agreement check reads it (its curves, surfaces and pcurves in the
/// kernel's evaluation types); a record too deep to convert is refused as unevaluable.
fn with_view<T>(
    b: &Brep,
    f: impl FnOnce(&solidcore::eval::agreement::View<'_>) -> std::result::Result<T, Mismatch>,
) -> std::result::Result<T, Mismatch> {
    use solidcore::eval::agreement as a;
    let unconvertible = |record: Record, e: Invalid| Mismatch {
        record,
        problem: Problem::Unevaluable(e.to_string()),
    };
    let index = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
    let mut curves = Vec::new();
    for (i, e) in b.edges.iter().enumerate() {
        curves.push(
            solidcore_convert::curve(e.parameters())
                .map_err(|err| unconvertible(Record::Edge(index(i)), err))?,
        );
    }
    let mut surfaces = Vec::new();
    for (i, f) in b.faces.iter().enumerate() {
        surfaces.push(
            solidcore_convert::surface(f.parameters())
                .map_err(|err| unconvertible(Record::Face(index(i)), err))?,
        );
    }
    let pcurves: Vec<Vec<Vec<solidcore::eval::Curve2>>> = b
        .faces
        .iter()
        .map(|f| {
            f.loops
                .iter()
                .map(|l| match l {
                    solidcore_record::brep::Loop::Edges { edges } => edges
                        .iter()
                        .map(|u| solidcore_convert::curve2(&u.pcurve))
                        .collect(),
                    solidcore_record::brep::Loop::Vertex { .. } => Vec::new(),
                })
                .collect()
        })
        .collect();
    let edges: Vec<a::Edge<'_>> = b
        .edges
        .iter()
        .zip(&curves)
        .map(|(e, curve)| a::Edge {
            curve,
            interval: e.interval,
            vertices: e.vertices,
            tolerance: e.tolerance,
        })
        .collect();
    let vertices: Vec<a::Vertex> = b
        .vertices
        .iter()
        .map(|v| a::Vertex {
            point: v.point,
            tolerance: v.tolerance,
        })
        .collect();
    let faces: Vec<a::Face<'_>> = b
        .faces
        .iter()
        .zip(&surfaces)
        .zip(&pcurves)
        .map(|((f, surface), pcs)| a::Face {
            surface,
            loops: f
                .loops
                .iter()
                .zip(pcs)
                .map(|(l, pcs)| match l {
                    solidcore_record::brep::Loop::Vertex { vertex } => a::Loop::Vertex(*vertex),
                    solidcore_record::brep::Loop::Edges { edges } => a::Loop::Edges(
                        edges
                            .iter()
                            .zip(pcs)
                            .map(|(u, pcurve)| a::Use {
                                edge: u.edge,
                                forward: u.forward,
                                pcurve,
                            })
                            .collect(),
                    ),
                })
                .collect(),
        })
        .collect();
    f(&a::View {
        edges: &edges,
        vertices: &vertices,
        faces: &faces,
    })
}
