//! Faces of a surface model that lie on each other and share an edge: a drawing program that
//! keeps its faces loose can hold several over the same area, all with the same EDGE_CURVEs. Two
//! such faces leave their edge in one direction with one bend, so there is no order of the faces
//! round it (`solidcore::eval::pcurve::radial_order`), and the record's edge needs one.
//!
//! The faces do not bound one another there, so each is a sheet of its own along that edge: the
//! first keeps the edge with every other face that has a place round it, and each of the rest
//! gets a copy of the edge. The two copies have the same curve, interval and vertices, so no
//! point moves. Closed shells that share a wall, each listing it, are two solids there: each has
//! the wall's edges with its own two faces, and is closed as the file says.
//!
//! Only a declared surface model is read so: a solid's shell with such an edge bounds no material
//! that could be told, and stays refused. So does a surface model's shell that is closed without
//! the faces lying on it: read as sheets, what it encloses would be lost.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve2, Shell};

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

/// Turns each solid of `brep`, a surface model whose closed shells each bound one, outward where
/// its faces face inward: the file may write it either way round, and one facing inward would be
/// taken from the rest. An inward shell inside another one's box is a cavity and is left, unless
/// it is one of the shells `sharing` a wall. Returns how many were turned.
pub(super) fn turn_solids_outward(brep: &mut Brep, sharing: &BTreeSet<usize>) -> R<usize> {
    let solids: Vec<usize> = brep.regions.iter().skip(1).filter(|r| !r.void).flat_map(|r| &r.shells).map(|&s| s as usize).collect();
    let mut inward: Vec<usize> =
        solids.iter().copied().filter(|&s| matches!(crate::kernel::shell_volume_positive_at_its_place(brep, s, false), Ok(false))).collect();
    if inward.iter().any(|s| !sharing.contains(s)) {
        let boxes: BTreeMap<usize, [[f64; 2]; 3]> = solids.iter().filter_map(|&s| Some((s, edge_box(brep, s)?))).collect();
        inward.retain(|s| sharing.contains(s) || !boxes.get(s).is_some_and(|own| boxes.values().any(|other| lies_in(own, other))));
    }
    for &shell in &inward {
        let Some(Shell::Faces { faces, .. }) = brep.shells.get_mut(shell) else { return Err("shell reference".into()) };
        for side in faces {
            side.forward = !side.forward;
        }
    }
    Ok(inward.len())
}

/// The box round the edges of shell `shell` of `brep`, low and high along x, y and z; `None` where
/// an edge has no certified range.
fn edge_box(brep: &Brep, shell: usize) -> Option<[[f64; 2]; 3]> {
    let Some(Shell::Faces { faces, .. }) = brep.shells.get(shell) else { return None };
    let own: BTreeSet<u32> = faces.iter().map(|f| f.face).collect();
    let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for edge in brep.edges.iter().filter(|e| e.uses.iter().any(|u| own.contains(&u.face))) {
        for (range, axis) in out.iter_mut().zip([Vec3::X, Vec3::Y, Vec3::Z]) {
            let on = crate::kernel::curve_axis_range(edge.parameters(), edge.interval, Vec3::ZERO, axis)?;
            *range = [range[0].min(on.lo), range[1].max(on.hi)];
        }
    }
    Some(out)
}

/// Whether the box `own` lies inside `other`, clear of its sides.
fn lies_in(own: &[[f64; 2]; 3], other: &[[f64; 2]; 3]) -> bool {
    own.iter().zip(other).all(|(a, b)| b[0] < a[0] && a[1] < b[1])
}

impl Assembly<'_> {
    /// Gives each face that lies on another along an edge of three or more uses an edge of its
    /// own there, and each closed shell one for its two faces ([`self`]). `pcs` and `forms` are
    /// the faces' pcurves and forms. Returns how many edges were added, and which closed shells
    /// share a wall. An edge whose uses have an order is left as it is, and so is one that
    /// has none for another reason, or one of a shell of `shells` that is closed without the faces
    /// lying on it: the read then refuses it by that reason.
    pub(super) fn part_stacked_faces(
        &mut self,
        shells: &[Vec<(u32, bool)>],
        pcs: &[Vec<Vec<Curve2>>],
        forms: &[Option<BSurface>],
    ) -> R<(usize, BTreeSet<usize>)> {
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
        let mut closed: BTreeMap<usize, usize> = BTreeMap::new();
        for (k, shell) in shells.iter().enumerate().filter(|(_, s)| self.closed(s)) {
            closed.extend(shell.iter().map(|(f, _)| (*f as usize, k)));
        }
        // the edges to copy, each with the two uses a closed shell has of it
        let mut whole = Vec::new();
        let mut parted = Vec::new();
        let mut sharing = BTreeSet::new();
        for (e, mut uses) in uses {
            if uses.len() <= 2 || self.ordered(e, &uses, pcs, forms)? {
                continue;
            }
            let mut of: BTreeMap<usize, Vec<Use>> = BTreeMap::new();
            for u in &uses {
                if let Some(k) = closed.get(&u.face) {
                    of.entry(*k).or_default().push(*u);
                }
            }
            of.retain(|_, own| own.len() == 2);
            if of.len() > 1 {
                sharing.extend(of.keys().copied());
            }
            if !of.is_empty() {
                uses.retain(|u| !closed.get(&u.face).is_some_and(|k| of.contains_key(k)));
                // where no other face has the edge, the first shell keeps it
                let keeps = usize::from(uses.is_empty());
                whole.extend(of.into_values().skip(keeps).map(|own| (e, own)));
                if uses.len() <= 2 || self.ordered(e, &uses, pcs, forms)? {
                    continue;
                }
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
        whole.extend(parted.into_iter().map(|(e, u)| (e, vec![u])));
        let added = whole.len();
        for (e, own_uses) in whole {
            let own = index(self.edges.len())?;
            let edge = self.edges.get(e as usize).cloned().ok_or("edge reference")?;
            self.edges.push(edge);
            for u in own_uses {
                let Some(Bound::Edges(es)) = self.faces.get_mut(u.face).and_then(|f| f.loops.get_mut(u.bound)) else {
                    return Err("loop reference".into());
                };
                es.get_mut(u.at).ok_or("edge reference")?.0 = own;
            }
        }
        Ok((added, sharing))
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
