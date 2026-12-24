//! Faces of a surface model that lie on each other and share an edge: a drawing program that
//! keeps its faces loose can hold several over the same area, all with the same EDGE_CURVEs. Two
//! such faces leave their edge in one direction with one bend, so there is no order of the faces
//! round it (`solidcore::eval::pcurve::radial_order`), and the record's edge needs one.
//!
//! The faces do not bound one another there, so each is a sheet of its own along that edge: the
//! first keeps the edge with every other face that has a place round it, and each of the rest
//! gets a copy of the edge. The two copies have the same curve, interval and vertices, so no
//! point moves. Only a declared surface model is read so: a solid's shell with such an edge
//! bounds no material that could be told, and stays refused. So does a surface model's shell that
//! is closed without the faces lying on it: read as sheets, what it encloses would be lost.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::brep::Curve2;

use super::{Assembly, BSurface, Bound, index};
use crate::read::R;

/// One use of an edge: its face, the edge loop among the face's bounds and among its pcurves,
/// and its position there.
#[derive(Clone, Copy)]
struct Use {
    face: usize,
    bound: usize,
    curves: usize,
    at: usize,
}

impl Assembly<'_> {
    /// Gives each face that lies on another along an edge of three or more uses an edge of its
    /// own there ([`self`]). `pcs` and `forms` are the faces' pcurves and forms. Returns how many
    /// edges were added. An edge whose uses have an order is left as it is, and so is one that
    /// has none for another reason, or one of a shell of `shells` that is closed without the faces
    /// lying on it: the read then refuses it by that reason.
    pub(super) fn part_stacked_faces(&mut self, shells: &[Vec<(u32, bool)>], pcs: &[Vec<Vec<Curve2>>], forms: &[Option<BSurface>]) -> R<usize> {
        let mut uses: BTreeMap<u32, Vec<Use>> = BTreeMap::new();
        for (face, f) in self.faces.iter().enumerate() {
            let mut curves = 0;
            for (bound, l) in f.loops.iter().enumerate() {
                let Bound::Edges(es) = l else { continue };
                for (at, (e, _)) in es.iter().enumerate() {
                    uses.entry(*e).or_default().push(Use { face, bound, curves, at });
                }
                curves += 1;
            }
        }
        let mut parted = Vec::new();
        for (e, uses) in uses {
            if uses.len() <= 2 || self.ordered(e, &uses, pcs, forms)? {
                continue;
            }
            let mut kept: Vec<Use> = Vec::new();
            let mut apart = Vec::new();
            for u in uses {
                kept.push(u);
                if !self.ordered(e, &kept, pcs, forms)? {
                    kept.pop();
                    apart.push(u);
                }
            }
            // no use has a direction: nothing here lies on anything
            if !kept.is_empty() {
                parted.extend(apart.into_iter().map(|u| (e, u)));
            }
        }
        let apart: BTreeSet<usize> = parted.iter().map(|(_, u)| u.face).collect();
        for shell in shells {
            let rest: Vec<(u32, bool)> = shell.iter().filter(|(f, _)| !apart.contains(&(*f as usize))).copied().collect();
            if rest.len() < shell.len() && !rest.is_empty() && self.closed(&rest) {
                parted.retain(|(_, u)| !shell.iter().any(|(f, _)| *f as usize == u.face));
            }
        }
        let added = parted.len();
        for (e, u) in parted {
            let own = index(self.edges.len())?;
            let edge = self.edges.get(e as usize).cloned().ok_or("edge reference")?;
            self.edges.push(edge);
            let Some(Bound::Edges(es)) = self.faces.get_mut(u.face).and_then(|f| f.loops.get_mut(u.bound)) else {
                return Err("loop reference".into());
            };
            es.get_mut(u.at).ok_or("edge reference")?.0 = own;
        }
        Ok(added)
    }

    /// Whether the faces of `uses` have an order round the edge `e`.
    fn ordered(&self, e: u32, uses: &[Use], pcs: &[Vec<Vec<Curve2>>], forms: &[Option<BSurface>]) -> R<bool> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let (curve, interval) = edge.form.as_ref().map_or((&edge.curve, edge.interval), |(c, i)| (c, *i));
        let mut faces = Vec::new();
        for u in uses {
            let face = self.faces.get(u.face).ok_or("face reference")?;
            let surface = forms.get(u.face).and_then(Option::as_ref).unwrap_or(&face.surface);
            let pcurve = pcs.get(u.face).and_then(|f| f.get(u.curves)).and_then(|l| l.get(u.at)).ok_or("pcurves")?;
            let Some(Bound::Edges(es)) = face.loops.get(u.bound) else {
                return Err("loop reference".into());
            };
            let &(_, forward) = es.get(u.at).ok_or("edge reference")?;
            faces.push((surface, pcurve, forward));
        }
        Ok(crate::kernel::radial_order(curve, interval, &faces).is_ok())
    }
}
