//! What a click on a rim or a surface picks: the pieces of a circular edge, or of a surface a seam
//! splits, found over the display mesh the viewport shows, so hover, click, box select and the
//! selection an agent is told about agree (picking, not modelling: see `xtask/src/mesh_decisions.rs`).

use solidcraft_kernel::api::record::Vec3;

use crate::Sel;
use crate::geom::prelude::*;

/// The point halfway along a polyline, by length (the first point of one with no length).
pub fn polyline_mid(pts: &[Vec3]) -> Vec3 {
    let len: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let l = w[0].dist(w[1]);
        if acc + l >= len * 0.5 && l > 0.0 {
            return w[0].lerp(w[1], (len * 0.5 - acc) / l);
        }
        acc += l;
    }
    pts.first().copied().unwrap_or_default()
}

/// The edges of body `b` that are one edge to the user with its edge `edge`, sorted, `edge` among
/// them: the pieces of a whole circle ([`MeshGeom::circular_rim`]) and those a curved surface's
/// seam ending on an edge splits it into, as a ball's seam splits a slot's arc
/// ([`crate::doc::ModelBody::whole_edge`], from the exact record). Only those `m`,
/// a mesh of `b` (whose edges are the record's), has. Hover, click and box select all take an
/// edge's pieces from here, so they agree.
pub fn edge_pieces(b: &crate::doc::ModelBody, m: &crate::geom::Mesh, edge: usize) -> Vec<usize> {
    edge_pieces_from(&b.running_on(), m, edge)
}

/// [`edge_pieces`], the whole edges read from `table`, the body's
/// [`crate::doc::ModelBody::running_on`]: a pass over many edges of one body (a marquee) reads
/// the table once and asks it for each edge.
pub fn edge_pieces_from(table: &solidcraft_kernel::RunningOn, m: &crate::geom::Mesh, edge: usize) -> Vec<usize> {
    let mut pieces = m.circular_rim(edge);
    pieces.extend(table.whole_edge(edge));
    pieces.sort_unstable();
    pieces.dedup();
    pieces.retain(|&i| m.edges.get(i).is_some());
    pieces
}

/// Expand a visible rim or surface into the kernel pieces a command needs. The original
/// face pick keeps its point (used by tools such as Hole and construction geometry).
pub fn grouped_selection(s: &crate::Session, sel: &Sel) -> Vec<Sel> {
    grouped_selection_in(&s.world_state().unwrap_or_default(), sel)
}

/// [`grouped_selection`] in the world `st`: the highlight, at every frame, asks it of the world
/// shown, which a joint drag drawn by moving its bodies keeps to the one it began on (asking the
/// session would place the drag's frame, every moved body again, #6325).
pub fn grouped_selection_in(st: &crate::doc::ModelState, sel: &Sel) -> Vec<Sel> {
    Grouping::default().group(st, sel)
}

/// One pass that groups many picks of one world, as a selection list or the clicks of a
/// selection: each body's whole-edge table ([`crate::doc::ModelBody::running_on`]) is read once
/// for the pass. A table a held body could not finish is not kept on the body, so grouping a
/// selection of many edges would work it out again for each edge (#30729 review); the pass keeps
/// it until it ends, and a later pass still reads the missing answers again. So are each body's
/// seam links ([`MeshGeom::surface_patches`]): read for each face of a selection of every face
/// of a faceted mesh, they made the highlight take seconds (#34268).
#[derive(Default)]
pub struct Grouping {
    running_on: std::collections::HashMap<String, std::sync::Arc<solidcraft_kernel::RunningOn>>,
    patches: std::collections::HashMap<String, crate::geom::SurfacePatches>,
    /// The edge pieces given so far, by body ([`Grouping::gave`]).
    given: std::collections::HashMap<String, std::collections::HashSet<usize>>,
}

impl Grouping {
    /// [`grouped_selection_in`], with this pass's tables.
    pub fn group(&mut self, st: &crate::doc::ModelState, sel: &Sel) -> Vec<Sel> {
        grouped_with(st, sel, self)
    }

    /// Whether this pass gave every piece of the edge `sel` before, so that a caller which keeps
    /// each piece once can go past it. A selected thread edge in 295 pieces is 295 picks, and each
    /// was grouped into the same 295 pieces (#7961). Never true of anything but an edge.
    pub fn gave(&mut self, st: &crate::doc::ModelState, sel: &Sel) -> bool {
        let Sel::Edge { body, index, .. } = sel else { return false };
        let Some(given) = self.given.get(body).filter(|given| given.contains(index)) else { return false };
        let Some(b) = st.body(body) else { return false };
        let table = self.running_on.entry(body.clone()).or_insert_with(|| b.running_on());
        edge_pieces_from(table, &b.mesh(), *index).iter().all(|i| given.contains(i))
    }
}

/// [`Grouping::group`]: `pass` holds the bodies' tables read so far.
fn grouped_with(st: &crate::doc::ModelState, sel: &Sel, pass: &mut Grouping) -> Vec<Sel> {
    match sel {
        Sel::Edge { body, index, .. } => {
            if let Some(b) = st.body(body) {
                let m = b.mesh();
                let table = pass.running_on.entry(body.clone()).or_insert_with(|| b.running_on());
                // The picked piece first, then the others in order, as a face pick keeps its
                // own: Measure takes the first piece of an edge a click selected.
                let mut pieces = edge_pieces_from(table, &m, *index);
                pieces.sort_by_key(|i| usize::from(i != index));
                pass.given.entry(body.clone()).or_default().extend(&pieces);
                return pieces
                    .into_iter()
                    .filter_map(|i| m.edges.get(i).map(|e| Sel::Edge { body: body.clone(), index: i, point: polyline_mid(e) }))
                    .collect();
            }
        }
        Sel::Face { body, index, .. } => {
            if let Some(b) = st.body(body) {
                let m = b.mesh();
                let mut patch = pass.patches.entry(body.clone()).or_insert_with(|| m.surface_patches()).patch(*index);
                patch.sort_by_key(|i| usize::from(i != index));
                return patch
                    .into_iter()
                    .filter_map(|i| {
                        if i == *index {
                            return Some(sel.clone());
                        }
                        m.triangles.iter().zip(&m.tri_face).find_map(|(t, f)| {
                            if *f as usize != i {
                                return None;
                            }
                            let [a, b, c] = m.tri(t)?;
                            Some(Sel::Face { body: body.clone(), index: i, point: (a + b + c) / 3.0 })
                        })
                    })
                    .collect();
            }
        }
        _ => {}
    }
    vec![sel.clone()]
}
