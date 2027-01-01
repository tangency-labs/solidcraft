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
    use cad_geom::disjoint::root;
    let mut parent: Vec<usize> = (0..b.faces.len()).collect();
    for edge in &b.edges {
        for pair in edge.uses.windows(2) {
            let [u, v] = pair else { continue };
            let (x, y) = (
                root(&mut parent, u.face as usize),
                root(&mut parent, v.face as usize),
            );
            if let Some(slot) = parent.get_mut(x.max(y)) {
                *slot = x.min(y);
            }
        }
    }
    let mut part_at = std::collections::BTreeMap::new();
    let mut meeting = None::<u32>;
    for edge in &b.edges {
        let Some(u) = edge.uses.first() else {
            continue;
        };
        let part = root(&mut parent, u.face as usize);
        for v in edge.vertices {
            if *part_at.entry(v).or_insert(part) != part {
                meeting = Some(meeting.map_or(v, |least| least.min(v)));
            }
        }
    }
    meeting
}

/// How a piece of a record stands once patches are sewn into it ([`patched_pieces`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shut {
    /// Every edge has a face or a patch on both sides.
    Closed,
    /// Closed by patches that lie in the one plane of its faces: a shell of no volume.
    Doubled,
    /// Some edge has one face and no patch.
    Open,
}

/// Faces that shared edges join, with the patches along their edges ([`patched_pieces`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchedPiece {
    /// Its faces, ascending.
    pub faces: Vec<usize>,
    /// Its patches, ascending.
    pub patches: Vec<usize>,
    /// How it stands with them.
    pub shut: Shut,
}

/// The pieces of `b` with `patches` sewn in, in order of their lowest faces. Each patch is the
/// record edges it runs along. Faces and patches that share an edge are one piece, read from the
/// edges' uses (a record shell can also be joined at a vertex alone); a piece is closed when a
/// patch runs along every edge only one face uses. A closed piece with patches whose faces are all
/// in one plane, within the record's tolerance inside the box from `min` to `max`
/// ([`crate::face_surface::same_surface`]; the body's box), is a sheet they only double. For
/// explicit planes the patches between edges of that plane are taken to lie in it. A spline can ask
/// for a tangent fill, so its piece also needs the actual `fills` (one per patch in order), all in
/// that plane. With no fills supplied only explicit planes qualify. A patch along some edges only,
/// or one that joins it to faces out of its plane, does not double it.
///
/// # Errors
/// [`crate::Error::Argument`] for a patch along an edge past the record's or a mismatched
/// number of fills; the kernel's for a plane of no normal or an empty or nonfinite box.
pub fn patched_pieces(
    b: &Brep,
    patches: &[Vec<usize>],
    fills: &[&Brep],
    min: [f64; 3],
    max: [f64; 3],
) -> crate::Result<Vec<PatchedPiece>> {
    use cad_geom::disjoint::{join_least, root};

    if !fills.is_empty() && fills.len() != patches.len() {
        return Err(crate::Error::Argument);
    }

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
            join_least(&mut parent, first, side);
        }
    }
    let mut pieces = std::collections::BTreeMap::<usize, PatchedPiece>::new();
    for i in 0..faces + patches.len() {
        let piece = pieces
            .entry(root(&mut parent, i))
            .or_insert_with(|| PatchedPiece {
                faces: Vec::new(),
                patches: Vec::new(),
                shut: Shut::Closed,
            });
        match i.checked_sub(faces) {
            Some(patch) => piece.patches.push(patch),
            None => piece.faces.push(i),
        }
    }
    for (edge, by) in b.edges.iter().zip(&along) {
        if let ([open], []) = (edge.uses.as_slice(), by.as_slice()) {
            if let Some(piece) = pieces.get_mut(&root(&mut parent, open.face as usize)) {
                piece.shut = Shut::Open;
            }
        }
    }
    let mut out: Vec<PatchedPiece> = pieces.into_values().collect();
    for piece in &mut out {
        if piece.shut == Shut::Closed
            && !piece.patches.is_empty()
            && in_one_plane(b, &piece.faces, &piece.patches, fills, min, max)?
        {
            piece.shut = Shut::Doubled;
        }
    }
    Ok(out)
}

/// The vector area `½ ∮ x × dx` of the sheet `faces`, round its free edges
/// ([`solidcore::query::rim_turn::loop_area`]), whatever the surface between them. Its length is the
/// area of the flat view that shows most of the sheet: all of it for a flat one, and the smaller a
/// part the farther the sheet comes round, 1/2 for a half ball and 0 for the wall of a tube. `None`
/// where a free edge is in no shell's face or has no exact spline form (a traced intersection curve).
///
/// # Errors
/// The kernel's, for an edge it cannot evaluate.
pub fn sheet_vector_area(b: &Brep, faces: &[usize]) -> crate::Result<Option<[f64; 3]>> {
    let mut rim = Vec::new();
    for edge in &b.edges {
        let [u] = edge.uses.as_slice() else { continue };
        if !faces.contains(&(u.face as usize)) {
            continue;
        }
        let Some(forward) = shell_side(b, u.face) else {
            return Ok(None);
        };
        let Ok((curve, _)) = crate::tspline_attach::edge_curve(b, edge) else {
            return Ok(None);
        };
        rim.push((curve, u.upper != forward));
    }
    if rim.is_empty() {
        return Ok(Some([0.0; 3]));
    }
    let rim: Vec<_> = rim.iter().map(|(curve, along)| (curve, *along)).collect();
    let area = solidcore::query::rim_turn::loop_area(&rim).map_err(crate::error::status)?;
    Ok(Some([area.x, area.y, area.z]))
}

/// The side the first shell that holds record face `face` uses it by.
fn shell_side(b: &Brep, face: u32) -> Option<bool> {
    b.shells.iter().find_map(|shell| match shell {
        solidcore_record::brep::Shell::Faces { faces, .. } => {
            faces.iter().find(|f| f.face == face).map(|f| f.forward)
        }
        _ => None,
    })
}

/// A spline must be a plane over its whole positive-weight control hull, to roundoff.
/// Neither a flat boundary nor a face tolerance large enough to hide a bow is a proof. The plane is
/// read off the control points: a flat net can have no normal at the middle of its range, where it
/// folds back on itself or comes to a stop.
fn sheet_plane(b: &Brep, f: usize) -> crate::Result<Option<crate::face_surface::Analytic>> {
    use crate::datum::{face_analytic, Analytic as Datum};
    use crate::face_surface::Analytic;
    use crate::surface_cvs::{kernel_surface, RecordNet};
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::surface::implicit::{plane_of_net, Implicit};

    let face = b.faces.get(f).ok_or(crate::Error::Argument)?;
    let (u, v, net) = match &face.surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
            return Ok(match face_analytic(b, f)? {
                Datum::Plane { point, normal } => Some(Analytic::Plane { point, normal }),
                _ => None,
            })
        }
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (u_knots, v_knots, RecordNet::Plain(points)),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (u_knots, v_knots, RecordNet::Rational(homogeneous)),
        _ => return Ok(None),
    };
    // No box: a weight that is not positive, whose surface can leave its hull.
    if net.hull_box().is_none() {
        return Ok(None);
    }
    let Ok(form) = kernel_surface(u, v, net) else {
        return Ok(None);
    };
    Ok(match plane_of_net(&BSplineSurface::from_gw_nurb(&form)) {
        Ok(Some(Implicit::Plane { origin, normal })) => Some(Analytic::Plane {
            point: origin.to_array(),
            normal: normal.to_array(),
        }),
        _ => None,
    })
}

fn in_one_plane(
    b: &Brep,
    faces: &[usize],
    patches: &[usize],
    fills: &[&Brep],
    min: [f64; 3],
    max: [f64; 3],
) -> crate::Result<bool> {
    let Some((&first, rest)) = faces.split_first() else {
        return Ok(false);
    };
    let Some(support) = sheet_plane(b, first)? else {
        return Ok(false);
    };
    let on_plane = |record: &Brep, f| {
        let Some(other) = sheet_plane(record, f)? else {
            return Ok(false);
        };
        crate::face_surface::same_surface(support, other, b.tolerance, min, max)
    };
    for &f in rest {
        if !on_plane(b, f)? {
            return Ok(false);
        }
    }
    if faces.iter().any(|&f| {
        matches!(
            b.faces.get(f).map(|face| &face.surface),
            Some(Surface::Spline { .. } | Surface::RationalSpline { .. })
        )
    }) {
        for &i in patches {
            let Some(fill) = fills.get(i) else {
                return Ok(false);
            };
            if fill.faces.is_empty() {
                return Ok(false);
            }
            for f in 0..fill.faces.len() {
                if !on_plane(fill, f)? {
                    return Ok(false);
                }
            }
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
