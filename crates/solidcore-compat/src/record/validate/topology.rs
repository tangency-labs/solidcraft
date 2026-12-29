// Written for solidcorex. Apache-2.0.
//! The structural rules of the topology records: references, loops, regions and shells, each
//! edge's list of uses and the canonical order. Indices are hostile: every lookup is checked,
//! and the work is linear in the records.

use std::collections::HashSet;

use super::{Site, StructureCause as C, StructureError, Table};
use crate::record::{Brep, EdgeUseRef, Loop, Shell};

type R<T = ()> = Result<T, StructureError>;

/// How far a pcurve's interval may differ from its edge's: this fraction of the interval's
/// magnitude (at least 1), room for a linear remap's rounding and nothing more.
const PCURVE_INTERVAL: f64 = 1e-9;

fn fail<T>(site: Site, cause: C) -> R<T> {
    Err(StructureError::at(site, cause))
}

fn get<T>(items: &[T], i: u32, site: Site) -> R<&T> {
    items
        .get(i as usize)
        .ok_or_else(|| StructureError::at(site, C::Reference))
}

/// A table's first-appearance order: `visit` takes the indices as they turn up, and the first
/// of each must be the next in index order.
struct Order {
    seen: Vec<bool>,
    next: usize,
    table: Table,
}

impl Order {
    fn new(n: usize, table: Table) -> Self {
        Self {
            seen: vec![false; n],
            next: 0,
            table,
        }
    }

    fn visit(&mut self, i: u32, site: Site) -> R<bool> {
        let table = self.table;
        let slot = self
            .seen
            .get_mut(i as usize)
            .ok_or_else(|| StructureError::at(site, C::Reference))?;
        if *slot {
            return Ok(false);
        }
        if i as usize != self.next {
            return fail(site, C::Order(table));
        }
        *slot = true;
        self.next += 1;
        Ok(true)
    }

    fn complete(&self) -> R {
        if self.next == self.seen.len() {
            Ok(())
        } else {
            fail(Site::Body, C::Order(self.table))
        }
    }
}

fn index(i: usize) -> R<u32> {
    u32::try_from(i).map_err(|_| StructureError::at(Site::Body, C::Reference))
}

fn pcurve_interval(p: Option<[f64; 2]>, edge: [f64; 2]) -> bool {
    let Some(p) = p else { return false };
    let scale = PCURVE_INTERVAL * 1f64.max(edge[0].abs()).max(edge[1].abs());
    (p[0] - edge[0]).abs() <= scale && (p[1] - edge[1]).abs() <= scale
}

fn pcurve_domain(c: &crate::record::Curve2) -> Option<[f64; 2]> {
    let (k, count) = match c {
        crate::record::Curve2::Spline { knots, points } => (knots, points.len()),
        crate::record::Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
    };
    let degree = k.len().checked_sub(count.checked_add(1)?)?;
    Some([*k.get(degree)?, *k.get(count)?])
}

/// `regions`: whether each shell must sit in the regions its closure gives (a sheets build,
/// which ignores regions, asks not).
pub(super) fn check(b: &Brep, regions: bool) -> R {
    // Regions and shells: which regions list each shell, and as whose outer shell.
    let mut listed = vec![0u32; b.shells.len()];
    let mut outer_of = vec![0u32; b.shells.len()];
    let infinite = b
        .regions
        .first()
        .ok_or_else(|| StructureError::at(Site::Body, C::RegionCount))?;
    if infinite.void {
        return fail(Site::Region(0), C::InfiniteVoid);
    }
    // The last region (from 1) to list each shell: a repeat within one region shows in one
    // lookup, so the check stays linear however many shells and regions there are.
    let mut last_region = vec![0usize; b.shells.len()];
    for (r, region) in b.regions.iter().enumerate() {
        let site = Site::Region(index(r)?);
        if region.shells.len() > b.shells.len() {
            return fail(site, C::Reference);
        }
        for (k, &s) in region.shells.iter().enumerate() {
            let last = last_region
                .get_mut(s as usize)
                .ok_or_else(|| StructureError::at(site, C::Reference))?;
            if *last == r + 1 {
                return fail(site, C::ShellListedTwice);
            }
            *last = r + 1;
            if let Some(n) = listed.get_mut(s as usize) {
                *n += 1;
            }
            if r > 0 && k == 0 {
                if !matches!(get(&b.shells, s, site)?, Shell::Faces { .. }) {
                    return fail(site, C::OuterShellNotFaces);
                }
                if let Some(n) = outer_of.get_mut(s as usize) {
                    *n += 1;
                }
            }
        }
        if r > 0 && region.shells.is_empty() {
            return fail(site, C::NoOuterShell);
        }
    }

    // Faces: who uses each one. Shells: wire edges and vertex shells.
    let mut face_uses: Vec<Vec<(usize, bool)>> = vec![Vec::new(); b.faces.len()];
    for (s, shell) in b.shells.iter().enumerate() {
        let site = Site::Shell(index(s)?);
        match shell {
            Shell::Faces { faces, wires } => {
                if faces.is_empty() {
                    return fail(site, C::EmptyShell);
                }
                for f in faces {
                    face_uses
                        .get_mut(f.face as usize)
                        .ok_or_else(|| StructureError::at(site, C::Reference))?
                        .push((s, f.forward));
                }
                for &e in wires {
                    if !get(&b.edges, e, site)?.uses.is_empty() {
                        return fail(site, C::WireEdgeUsed);
                    }
                }
            }
            Shell::Wire { edges } => {
                if edges.is_empty() {
                    return fail(site, C::EmptyShell);
                }
                for &e in edges {
                    if !get(&b.edges, e, site)?.uses.is_empty() {
                        return fail(site, C::WireEdgeUsed);
                    }
                }
            }
            Shell::Vertex { vertex } => {
                get(&b.vertices, *vertex, site)?;
            }
        }
    }
    for (fi, uses) in face_uses.iter().enumerate() {
        let site = Site::Face(index(fi)?);
        match uses.as_slice() {
            [_] => {}
            [(a, fa), (c, fc)] => {
                if a == c || fa == fc {
                    return fail(site, C::FaceSides);
                }
            }
            _ => return fail(site, C::FaceUses),
        }
    }
    for (fi, f) in b.faces.iter().enumerate() {
        let face = index(fi)?;
        if !matches!(f.loops.first(), Some(Loop::Edges { .. })) {
            return fail(Site::Face(face), C::OuterLoopNotEdges);
        }
        for (li, l) in f.loops.iter().enumerate() {
            let lsite = Site::Loop {
                face,
                r#loop: index(li)?,
            };
            match l {
                Loop::Vertex { vertex } => {
                    get(&b.vertices, *vertex, lsite)?;
                }
                Loop::Edges { edges } => {
                    if edges.is_empty() {
                        return fail(lsite, C::EmptyLoop);
                    }
                    let (mut first, mut last) = (None, None);
                    for (pi, u) in edges.iter().enumerate() {
                        let usite = Site::Use {
                            face,
                            r#loop: index(li)?,
                            position: index(pi)?,
                        };
                        let edge = get(&b.edges, u.edge, usite)?;
                        let [a, z] = edge.vertices;
                        let (start, end) = if u.forward { (a, z) } else { (z, a) };
                        if last.is_some_and(|v| v != start) {
                            return fail(usite, C::DisconnectedLoop);
                        }
                        first.get_or_insert(start);
                        last = Some(end);
                        if !pcurve_interval(pcurve_domain(&u.pcurve), edge.interval) {
                            return fail(usite, C::PcurveInterval);
                        }
                    }
                    if first != last {
                        return fail(lsite, C::OpenLoop);
                    }
                }
            }
        }
    }

    // Shells: a closed face shell (every edge on its faces used at least twice among them)
    // separates two regions and encloses one; any other shell lies in one region.
    let mut count = vec![0u32; b.edges.len()];
    for (s, shell) in b.shells.iter().enumerate() {
        let (listed, outer) = (
            listed.get(s).copied().unwrap_or(0),
            outer_of.get(s).copied().unwrap_or(0),
        );
        let closed = match shell {
            Shell::Faces { faces, .. } => {
                let edges = || {
                    faces
                        .iter()
                        .filter_map(|f| b.faces.get(f.face as usize))
                        .flat_map(|f| &f.loops)
                        .flat_map(|l| match l {
                            Loop::Edges { edges } => edges.as_slice(),
                            Loop::Vertex { .. } => &[],
                        })
                };
                for u in edges() {
                    if let Some(n) = count.get_mut(u.edge as usize) {
                        *n = n.saturating_add(1);
                    }
                }
                let closed = edges().all(|u| count.get(u.edge as usize).is_some_and(|n| *n >= 2));
                for u in edges() {
                    if let Some(n) = count.get_mut(u.edge as usize) {
                        *n = 0;
                    }
                }
                closed
            }
            Shell::Wire { .. } | Shell::Vertex { .. } => false,
        };
        let ok = if closed {
            listed == 2 && outer == 1
        } else {
            listed == 1 && outer == 0
        };
        if regions && !ok {
            return fail(Site::Shell(index(s)?), C::ShellRegions { closed });
        }
    }

    // Canonical order. Shells and faces in first appearance walking regions, shells, oriented
    // faces; each face is walked in the direction its first oriented face gives.
    let mut shells = Order::new(b.shells.len(), Table::Shells);
    let mut faces = Order::new(b.faces.len(), Table::Faces);
    let mut direction = vec![true; b.faces.len()];
    for (ri, region) in b.regions.iter().enumerate() {
        for &s in &region.shells {
            if !shells.visit(s, Site::Region(index(ri)?))? {
                continue;
            }
            if let Some(Shell::Faces { faces: uses, .. }) = b.shells.get(s as usize) {
                for f in uses {
                    if faces.visit(f.face, Site::Shell(s))?
                        && let Some(d) = direction.get_mut(f.face as usize)
                    {
                        *d = f.forward;
                    }
                }
            }
        }
    }
    shells.complete()?;
    faces.complete()?;

    // Edges in first appearance walking faces, loops, oriented edges (backwards in a face whose
    // first side is reversed), then wire edges walking shells; each edge's uses in that walk's
    // order, the first one primary.
    let mut edges = Order::new(b.edges.len(), Table::Edges);
    let mut walked: Vec<Vec<EdgeUseRef>> = vec![Vec::new(); b.edges.len()];
    for (fi, f) in b.faces.iter().enumerate() {
        let forward = direction.get(fi).copied().unwrap_or(true);
        for (li, l) in f.loops.iter().enumerate() {
            let Loop::Edges { edges: uses } = l else {
                continue;
            };
            let n = uses.len();
            for k in 0..n {
                let p = if forward { k } else { n - 1 - k };
                let site = Site::Use {
                    face: index(fi)?,
                    r#loop: index(li)?,
                    position: index(p)?,
                };
                let u = uses
                    .get(p)
                    .ok_or_else(|| StructureError::at(site, C::Reference))?;
                edges.visit(u.edge, site)?;
                let at = EdgeUseRef {
                    face: index(fi)?,
                    r#loop: index(li)?,
                    position: index(p)?,
                    upper: !u.forward,
                };
                walked
                    .get_mut(u.edge as usize)
                    .ok_or_else(|| StructureError::at(site, C::Reference))?
                    .push(at);
            }
        }
    }
    for (si, shell) in b.shells.iter().enumerate() {
        let wires = match shell {
            Shell::Faces { wires, .. } => wires.as_slice(),
            Shell::Wire { edges } => edges.as_slice(),
            Shell::Vertex { .. } => &[],
        };
        for &e in wires {
            edges.visit(e, Site::Shell(index(si)?))?;
        }
    }
    edges.complete()?;
    for (ei, (edge, walked)) in b.edges.iter().zip(&walked).enumerate() {
        let site = Site::Edge(index(ei)?);
        if edge.uses.len() != walked.len() {
            return fail(site, C::UseList);
        }
        if edge.uses.first() != walked.first() {
            return fail(site, C::PrimaryUse);
        }
        // As many entries as uses, and each one a use not listed before: each use once.
        let mut left: HashSet<EdgeUseRef> = walked.iter().copied().collect();
        for u in &edge.uses {
            if !left.remove(u) {
                return fail(site, C::UseMismatch);
            }
        }
    }

    // Vertices in first appearance walking edges (start, end), then vertex loops walking faces
    // and loops, then vertex shells walking shells.
    let mut vertices = Order::new(b.vertices.len(), Table::Vertices);
    for (ei, e) in b.edges.iter().enumerate() {
        for &v in &e.vertices {
            vertices.visit(v, Site::Edge(index(ei)?))?;
        }
    }
    for (fi, f) in b.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            if let Loop::Vertex { vertex } = l {
                vertices.visit(
                    *vertex,
                    Site::Loop {
                        face: index(fi)?,
                        r#loop: index(li)?,
                    },
                )?;
            }
        }
    }
    for (si, shell) in b.shells.iter().enumerate() {
        if let Shell::Vertex { vertex } = shell {
            vertices.visit(*vertex, Site::Shell(index(si)?))?;
        }
    }
    vertices.complete()
}
