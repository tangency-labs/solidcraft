//! The base-class checks every topology class runs first.
//!
//! Upstream: `source/SMLib/src/SmTopology.cpp`, `SmOwningTopology.cpp`,
//! `SmSAGObject.cpp`, `SmAObject.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `topology` | `SmTopology::AssertValid` |
//! | `owning` | `SmOwningTopology::AssertValid` |
//! | `sag_object` | `SmSAGObject::AssertValid` |
//! | `Index` | the owners' doubly linked lists (`IsInList`) |
//!
//! Deviations: the list rings, contexts and marks are intrinsic to the arenas (tests
//! 1-8 of `SmTopology` and 0, 1, 3-5 of `SmOwningTopology` always pass). List
//! membership (`SmTopology` test 0) and the children's owner back links
//! (`SmOwningTopology` test 2) are checked against an index built once per run instead
//! of walking each owner's list for every member (upstream is quadratic).

use std::collections::BTreeSet;

use super::{class, Cx};
use crate::error::{EntityRef, Result};
use crate::geom::a_object;
use crate::topology::shell::ShellMembers;
use crate::topology::{Brep, BrepId, EdgeId, FaceId, FaceuseId, RegionId, ShellId, VertexId};

/// The owner of a topology object's list (`m_pListOwner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Owner {
    /// A topology object that owns the list.
    Entity(EntityRef),
    /// The B-rep's face list head (`m_pFaceListHead`).
    FaceList,
    /// The B-rep's edge list head (`m_pEdgeListHead`).
    EdgeList,
    /// The B-rep's vertex list head (`m_pVertexListHead`).
    VertexList,
}

#[derive(Clone, Copy, Default)]
enum OwnerSlot<T> {
    #[default]
    Empty,
    One(T),
    Overflow,
}

fn insert_owner_slot<T: Copy + PartialEq>(
    slots: &mut [OwnerSlot<T>],
    idx: usize,
    owner_id: T,
    member: EntityRef,
    overflow: &mut BTreeSet<(Owner, EntityRef)>,
    make_owner: impl Fn(T) -> Owner,
) {
    match slots.get_mut(idx) {
        Some(slot) => match *slot {
            OwnerSlot::Empty => *slot = OwnerSlot::One(owner_id),
            OwnerSlot::One(prev) if prev == owner_id => {}
            OwnerSlot::One(prev) => {
                overflow.insert((make_owner(prev), member));
                overflow.insert((make_owner(owner_id), member));
                *slot = OwnerSlot::Overflow;
            }
            OwnerSlot::Overflow => {
                overflow.insert((make_owner(owner_id), member));
            }
        },
        None => {
            overflow.insert((make_owner(owner_id), member));
        }
    }
}

fn lookup_owner_slot<T: Copy + PartialEq>(
    slots: &[OwnerSlot<T>],
    idx: usize,
    expected: T,
    owner: Owner,
    member: EntityRef,
    overflow: &BTreeSet<(Owner, EntityRef)>,
) -> bool {
    match slots.get(idx).copied() {
        Some(OwnerSlot::Empty) => false,
        Some(OwnerSlot::One(actual)) => actual == expected,
        Some(OwnerSlot::Overflow) | None => overflow.contains(&(owner, member)),
    }
}

/// Every (owner, member) pair of the B-rep's lists.
pub(super) enum Index {
    Direct,
    Full(Box<FullIndex>),
}

/// Each member's owner, by the member's number, and the pairs that fit no such slot.
pub(super) struct FullIndex {
    in_brep_regions: Vec<bool>,
    in_face_list: Vec<bool>,
    in_edge_list: Vec<bool>,
    in_vertex_list: Vec<bool>,
    shell_region: Vec<OwnerSlot<RegionId>>,
    faceuse_shell: Vec<OwnerSlot<ShellId>>,
    loopuse_faceuse: Vec<OwnerSlot<FaceuseId>>,
    loop_face: Vec<OwnerSlot<FaceId>>,
    edgeuse_edge: Vec<OwnerSlot<EdgeId>>,
    vertexuse_vertex: Vec<OwnerSlot<VertexId>>,
    overflow: BTreeSet<(Owner, EntityRef)>,
}

impl Index {
    /// One edge can reach a vertex with thousands of uses. Each use
    /// checks membership in the same list, so charge the expanded lists
    /// before choosing linear lookups. Leave invalid IDs to validation.
    pub(super) fn for_local(
        b: &Brep,
        faces: &[FaceId],
        edges: &[EdgeId],
        vertices: &[VertexId],
    ) -> Self {
        const LIMIT: usize = 64;
        let mut work = faces.len().saturating_add(edges.len());
        let mut lengths = vertices
            .iter()
            .map(|&v| b.vertex(v).map(|v| v.vertexuses.len()))
            .chain(edges.iter().map(|&e| b.edge(e).map(|e| e.edgeuses.len())))
            .chain(faces.iter().map(|&f| b.face(f).map(|f| f.loops.len())));
        if work > LIMIT
            || lengths.any(|len| {
                work = work.saturating_add(len.unwrap_or(usize::MAX));
                work > LIMIT
            })
        {
            Self::new(b)
        } else {
            Self::Direct
        }
    }

    /// Indexes the lists of `b`.
    pub(super) fn new(b: &Brep) -> Self {
        let region_slots = b
            .regions()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let shell_slots = b
            .shells()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let faceuse_slots = b
            .faceuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let loopuse_slots = b
            .loopuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let face_slots = b
            .faces()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let loop_slots = b
            .loops()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let edge_slots = b
            .edges()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let edgeuse_slots = b
            .edgeuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let vertex_slots = b
            .vertices()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let vertexuse_slots = b
            .vertexuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);

        let mut in_brep_regions = vec![false; region_slots];
        let mut in_face_list = vec![false; face_slots];
        let mut in_edge_list = vec![false; edge_slots];
        let mut in_vertex_list = vec![false; vertex_slots];
        let mut shell_region = vec![OwnerSlot::Empty; shell_slots];
        let mut faceuse_shell = vec![OwnerSlot::Empty; faceuse_slots];
        let mut loopuse_faceuse = vec![OwnerSlot::Empty; loopuse_slots];
        let mut loop_face = vec![OwnerSlot::Empty; loop_slots];
        let mut edgeuse_edge = vec![OwnerSlot::Empty; edgeuse_slots];
        let mut vertexuse_vertex = vec![OwnerSlot::Empty; vertexuse_slots];
        let mut overflow = BTreeSet::new();

        let brep = Owner::Entity(EntityRef::Brep(BrepId::from_index(0)));
        for r in b.region_links() {
            if let Some(slot) = in_brep_regions.get_mut(r.index() as usize) {
                *slot = true;
            } else {
                overflow.insert((brep, EntityRef::Region(r)));
            }
        }
        for (r, region) in b.regions().iter() {
            for &s in &region.shells {
                insert_owner_slot(
                    &mut shell_region,
                    s.index() as usize,
                    r,
                    EntityRef::Shell(s),
                    &mut overflow,
                    |id| Owner::Entity(EntityRef::Region(id)),
                );
            }
        }
        for (s, shell) in b.shells().iter() {
            if let ShellMembers::Faceuses(fus) = &shell.members {
                for &fu in fus {
                    insert_owner_slot(
                        &mut faceuse_shell,
                        fu.index() as usize,
                        s,
                        EntityRef::Faceuse(fu),
                        &mut overflow,
                        |id| Owner::Entity(EntityRef::Shell(id)),
                    );
                }
            }
        }
        for (fu, faceuse) in b.faceuses().iter() {
            for &lu in &faceuse.loopuses {
                insert_owner_slot(
                    &mut loopuse_faceuse,
                    lu.index() as usize,
                    fu,
                    EntityRef::Loopuse(lu),
                    &mut overflow,
                    |id| Owner::Entity(EntityRef::Faceuse(id)),
                );
            }
        }
        for &f in b.face_list() {
            if let Some(slot) = in_face_list.get_mut(f.index() as usize) {
                *slot = true;
            } else {
                overflow.insert((Owner::FaceList, EntityRef::Face(f)));
            }
        }
        for (f, face) in b.faces().iter() {
            for &l in &face.loops {
                insert_owner_slot(
                    &mut loop_face,
                    l.index() as usize,
                    f,
                    EntityRef::Loop(l),
                    &mut overflow,
                    |id| Owner::Entity(EntityRef::Face(id)),
                );
            }
        }
        for &e in b.edge_list() {
            if let Some(slot) = in_edge_list.get_mut(e.index() as usize) {
                *slot = true;
            } else {
                overflow.insert((Owner::EdgeList, EntityRef::Edge(e)));
            }
        }
        for (e, edge) in b.edges().iter() {
            for &eu in &edge.edgeuses {
                insert_owner_slot(
                    &mut edgeuse_edge,
                    eu.index() as usize,
                    e,
                    EntityRef::Edgeuse(eu),
                    &mut overflow,
                    |id| Owner::Entity(EntityRef::Edge(id)),
                );
            }
        }
        for &v in b.vertex_list() {
            if let Some(slot) = in_vertex_list.get_mut(v.index() as usize) {
                *slot = true;
            } else {
                overflow.insert((Owner::VertexList, EntityRef::Vertex(v)));
            }
        }
        for (v, vertex) in b.vertices().iter() {
            for &vu in &vertex.vertexuses {
                insert_owner_slot(
                    &mut vertexuse_vertex,
                    vu.index() as usize,
                    v,
                    EntityRef::Vertexuse(vu),
                    &mut overflow,
                    |id| Owner::Entity(EntityRef::Vertex(id)),
                );
            }
        }
        Self::Full(Box::new(FullIndex {
            in_brep_regions,
            in_face_list,
            in_edge_list,
            in_vertex_list,
            shell_region,
            faceuse_shell,
            loopuse_faceuse,
            loop_face,
            edgeuse_edge,
            vertexuse_vertex,
            overflow,
        }))
    }

    fn contains(&self, b: &Brep, owner: Owner, member: EntityRef) -> bool {
        use EntityRef as E;
        if let Self::Full(full) = self {
            return full.contains(owner, member);
        }
        match (owner, member) {
            (Owner::FaceList, E::Face(f)) => b.face_list().contains(&f),
            (Owner::EdgeList, E::Edge(e)) => b.edge_list().contains(&e),
            (Owner::VertexList, E::Vertex(v)) => b.vertex_list().contains(&v),
            (Owner::Entity(E::Brep(id)), E::Region(r)) => {
                id == BrepId::from_index(0) && b.region_links().into_iter().any(|v| v == r)
            }
            (Owner::Entity(E::Region(r)), E::Shell(s)) => {
                b.region(r).is_ok_and(|v| v.shells.contains(&s))
            }
            (Owner::Entity(E::Shell(s)), E::Faceuse(f)) => b
                .shell(s)
                .is_ok_and(|v| matches!(&v.members, ShellMembers::Faceuses(fs) if fs.contains(&f))),
            (Owner::Entity(E::Faceuse(f)), E::Loopuse(l)) => {
                b.faceuse(f).is_ok_and(|v| v.loopuses.contains(&l))
            }
            (Owner::Entity(E::Face(f)), E::Loop(l)) => {
                b.face(f).is_ok_and(|v| v.loops.contains(&l))
            }
            (Owner::Entity(E::Edge(e)), E::Edgeuse(u)) => {
                b.edge(e).is_ok_and(|v| v.edgeuses.contains(&u))
            }
            (Owner::Entity(E::Vertex(v)), E::Vertexuse(u)) => {
                b.vertex(v).is_ok_and(|v| v.vertexuses.contains(&u))
            }
            _ => false,
        }
    }
}

impl FullIndex {
    fn contains(&self, owner: Owner, member: EntityRef) -> bool {
        match (owner, member) {
            (Owner::Entity(EntityRef::Brep(bid)), EntityRef::Region(r))
                if bid == BrepId::from_index(0) =>
            {
                self.in_brep_regions
                    .get(r.index() as usize)
                    .copied()
                    .unwrap_or_else(|| self.overflow.contains(&(owner, member)))
            }
            (Owner::FaceList, EntityRef::Face(f)) => self
                .in_face_list
                .get(f.index() as usize)
                .copied()
                .unwrap_or_else(|| self.overflow.contains(&(owner, member))),
            (Owner::EdgeList, EntityRef::Edge(e)) => self
                .in_edge_list
                .get(e.index() as usize)
                .copied()
                .unwrap_or_else(|| self.overflow.contains(&(owner, member))),
            (Owner::VertexList, EntityRef::Vertex(v)) => self
                .in_vertex_list
                .get(v.index() as usize)
                .copied()
                .unwrap_or_else(|| self.overflow.contains(&(owner, member))),
            (Owner::Entity(EntityRef::Region(r)), EntityRef::Shell(s)) => lookup_owner_slot(
                &self.shell_region,
                s.index() as usize,
                r,
                owner,
                member,
                &self.overflow,
            ),
            (Owner::Entity(EntityRef::Shell(s)), EntityRef::Faceuse(fu)) => lookup_owner_slot(
                &self.faceuse_shell,
                fu.index() as usize,
                s,
                owner,
                member,
                &self.overflow,
            ),
            (Owner::Entity(EntityRef::Faceuse(fu)), EntityRef::Loopuse(lu)) => lookup_owner_slot(
                &self.loopuse_faceuse,
                lu.index() as usize,
                fu,
                owner,
                member,
                &self.overflow,
            ),
            (Owner::Entity(EntityRef::Face(f)), EntityRef::Loop(l)) => lookup_owner_slot(
                &self.loop_face,
                l.index() as usize,
                f,
                owner,
                member,
                &self.overflow,
            ),
            (Owner::Entity(EntityRef::Edge(e)), EntityRef::Edgeuse(eu)) => lookup_owner_slot(
                &self.edgeuse_edge,
                eu.index() as usize,
                e,
                owner,
                member,
                &self.overflow,
            ),
            (Owner::Entity(EntityRef::Vertex(v)), EntityRef::Vertexuse(vu)) => lookup_owner_slot(
                &self.vertexuse_vertex,
                vu.index() as usize,
                v,
                owner,
                member,
                &self.overflow,
            ),
            _ => self.overflow.contains(&(owner, member)),
        }
    }
}

/// `m_pListOwner` of `e`.
fn list_owner(b: &Brep, e: EntityRef) -> Result<Option<Owner>> {
    Ok(match e {
        EntityRef::Brep(_) => None,
        EntityRef::Region(_) => Some(Owner::Entity(EntityRef::Brep(BrepId::from_index(0)))),
        EntityRef::Shell(s) => b
            .shell(s)?
            .region
            .map(|r| Owner::Entity(EntityRef::Region(r))),
        EntityRef::Faceuse(fu) => b
            .faceuse(fu)?
            .shell
            .map(|s| Owner::Entity(EntityRef::Shell(s))),
        EntityRef::Face(_) => Some(Owner::FaceList),
        EntityRef::Loop(l) => Some(Owner::Entity(EntityRef::Face(b.loop_(l)?.face))),
        EntityRef::Loopuse(lu) => b
            .loopuse(lu)?
            .faceuse
            .map(|fu| Owner::Entity(EntityRef::Faceuse(fu))),
        EntityRef::Edge(_) => Some(Owner::EdgeList),
        EntityRef::Edgeuse(eu) => b
            .edgeuse(eu)?
            .edge
            .map(|e| Owner::Entity(EntityRef::Edge(e))),
        EntityRef::Vertex(_) => Some(Owner::VertexList),
        EntityRef::Vertexuse(vu) => b
            .vertexuse(vu)?
            .vertex
            .map(|v| Owner::Entity(EntityRef::Vertex(v))),
    })
}

/// `SmTopology::AssertValid` of `e` (its `SmAObject` base first).
pub(super) fn topology(b: &Brep, cx: &mut Cx<'_>, e: EntityRef) -> Result<bool> {
    const C: i64 = class::TOPOLOGY;
    let mut rtn = true;

    // call the base class AssertValid
    rtn &= if cx.bases() {
        a_object::assert_valid(false)
    } else {
        true
    };

    // when this object is a member of an Owner's list
    if let Some(owner) = list_owner(b, e)? {
        // make sure this object is on owner's list
        let ok = !cx.rep.need(0) || cx.index.contains(b, owner, e);
        rtn &= cx.rep.this_bool(b, C, e, 0, ok)?;
        // the owner and this object should have the same context; this object's marks
        // are at most the context's (intrinsic)
        for test in 1..=4 {
            rtn &= cx.rep.this_bool(b, C, e, test, true)?;
        }
    } else {
        // should not be part of a peer list (intrinsic: arena lists have no peers)
        rtn &= cx.rep.this_bool(b, C, e, 5, true)?;
        rtn &= cx.rep.this_bool(b, C, e, 6, true)?;
    }

    // the doubly-linked list is a ring (intrinsic) and the owner's count is its length
    rtn &= cx.rep.this_bool(b, C, e, 7, true)?;
    rtn &= cx.rep.this_bool(b, C, e, 8, true)?;

    // all done
    Ok(rtn)
}

fn check_owned_list<T: Copy>(
    b: &Brep,
    cx: &mut Cx<'_>,
    e: EntityRef,
    members: &[T],
    typical: bool,
    check_owner: impl Fn(&Brep, T) -> Result<bool>,
) -> Result<bool> {
    const C: i64 = class::OWNING_TOPOLOGY;
    let mut rtn = true;
    if members.is_empty() {
        // has no list: the list size is zero (intrinsic)
        rtn &= cx.rep.this_bool(b, C, e, 5, true)?;
    } else {
        let size = members.len();
        for (count, &member) in members.iter().enumerate() {
            // check next/last pointer reciprocity (intrinsic)
            rtn &= cx.rep.this_bool(b, C, e, 1, true)?;
            // check owner pointers
            if typical {
                let ok = !cx.rep.need(0) || check_owner(b, member)?;
                rtn &= cx.rep.this_bool(b, C, e, 2, ok)?;
            }
            // check list length (intrinsic: the last member closes the ring)
            if count + 1 == size {
                rtn &= cx.rep.this_bool(b, C, e, 3, true)?;
            }
            // check for common contexts (intrinsic)
            rtn &= cx.rep.this_bool(b, C, e, 4, true)?;
        }
    }
    Ok(rtn)
}

/// `SmOwningTopology::AssertValid` of `e` (its `SmTopology` base first).
pub(super) fn owning(b: &Brep, cx: &mut Cx<'_>, e: EntityRef) -> Result<bool> {
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= topology(b, cx, e)?;
    }

    // when OwningTopology has a list of children (iterate arena slices directly)
    rtn &= match e {
        EntityRef::Brep(_) => {
            let regions = crate::topology::brep::p1::regions(b, None)?;
            check_owned_list(b, cx, e, &regions, true, |b, r| Ok(b.region(r)?.in_brep))?
        }
        EntityRef::Region(r) => check_owned_list(b, cx, e, &b.region(r)?.shells, true, |b, s| {
            Ok(b.shell(s)?.region == Some(r))
        })?,
        EntityRef::Shell(s) => match &b.shell(s)?.members {
            ShellMembers::Faceuses(fus) => check_owned_list(b, cx, e, fus, true, |b, fu| {
                Ok(b.faceuse(fu)?.shell == Some(s))
            })?,
            ShellMembers::Edgeuse(eu) => {
                check_owned_list(b, cx, e, std::slice::from_ref(eu), false, |_, _| Ok(true))?
            }
            ShellMembers::Vertexuse(vu) => {
                check_owned_list(b, cx, e, std::slice::from_ref(vu), false, |_, _| Ok(true))?
            }
            ShellMembers::Empty => check_owned_list::<()>(b, cx, e, &[], false, |_, ()| Ok(true))?,
        },
        EntityRef::Faceuse(fu) => {
            check_owned_list(b, cx, e, &b.faceuse(fu)?.loopuses, true, |b, lu| {
                Ok(b.loopuse(lu)?.faceuse == Some(fu))
            })?
        }
        EntityRef::Edge(x) => check_owned_list(b, cx, e, &b.edge(x)?.edgeuses, true, |b, eu| {
            Ok(b.edgeuse(eu)?.edge == Some(x))
        })?,
        EntityRef::Vertex(v) => {
            check_owned_list(b, cx, e, &b.vertex(v)?.vertexuses, true, |b, vu| {
                Ok(b.vertexuse(vu)?.vertex == Some(v))
            })?
        }
        _ => check_owned_list::<()>(b, cx, e, &[], true, |_, ()| Ok(true))?,
    };

    // all done
    Ok(rtn)
}

/// `SmSAGObject::AssertValid` of the B-rep (its `SmOwningTopology` base; no checks of
/// its own).
pub(super) fn sag_object(b: &Brep, cx: &mut Cx<'_>) -> Result<bool> {
    let mut rtn = true;
    if cx.bases() {
        rtn &= owning(b, cx, EntityRef::Brep(BrepId::from_index(0)))?;
    }
    Ok(rtn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::Kernel;

    #[test]
    fn flat_index_handles_valid_duplicate_owner_and_out_of_range() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 4.0, 4.0, 4.0)
            .unwrap();
        let idx = Index::new(&b);
        for &f in b.face_list() {
            assert!(idx.contains(&b, Owner::FaceList, EntityRef::Face(f)));
        }
        for (s, sh) in b.shells().iter() {
            if let ShellMembers::Faceuses(fus) = &sh.members {
                for &fu in fus {
                    assert!(idx.contains(
                        &b,
                        Owner::Entity(EntityRef::Shell(s)),
                        EntityRef::Faceuse(fu)
                    ));
                }
            }
        }
        // Corrupt case: add a second shell sharing an existing faceuse (exercises Overflow)
        // and check that both owners match while an unrelated shell does not.
        let (first_s, first_fu) = b
            .shells()
            .iter()
            .find_map(|(s, sh)| match &sh.members {
                ShellMembers::Faceuses(fus) => fus.first().copied().map(|fu| (s, fu)),
                _ => None,
            })
            .unwrap();
        let extra_s = b
            .add_shell_record(crate::topology::Shell {
                members: ShellMembers::Faceuses(vec![first_fu]),
                ..crate::topology::Shell::default()
            })
            .unwrap();
        let third_s = b
            .add_shell_record(crate::topology::Shell::default())
            .unwrap();
        let corrupt = Index::new(&b);
        assert!(corrupt.contains(
            &b,
            Owner::Entity(EntityRef::Shell(first_s)),
            EntityRef::Faceuse(first_fu)
        ));
        assert!(corrupt.contains(
            &b,
            Owner::Entity(EntityRef::Shell(extra_s)),
            EntityRef::Faceuse(first_fu)
        ));
        assert!(!corrupt.contains(
            &b,
            Owner::Entity(EntityRef::Shell(third_s)),
            EntityRef::Faceuse(first_fu)
        ));
    }
}

#[cfg(test)]
mod membership_tests {
    use super::*;

    /// Every (owner, member) pair of `b`'s lists, read off the lists one by one.
    fn pairs(b: &Brep) -> BTreeSet<(Owner, EntityRef)> {
        use EntityRef as E;
        let brep = Owner::Entity(E::Brep(BrepId::from_index(0)));
        let mut out = BTreeSet::new();
        out.extend(b.region_links().into_iter().map(|r| (brep, E::Region(r))));
        out.extend(b.face_list().iter().map(|&f| (Owner::FaceList, E::Face(f))));
        out.extend(b.edge_list().iter().map(|&e| (Owner::EdgeList, E::Edge(e))));
        out.extend(
            b.vertex_list()
                .iter()
                .map(|&v| (Owner::VertexList, E::Vertex(v))),
        );
        for (r, region) in b.regions().iter() {
            let owner = Owner::Entity(E::Region(r));
            out.extend(region.shells.iter().map(|&s| (owner, E::Shell(s))));
        }
        for (s, shell) in b.shells().iter() {
            if let ShellMembers::Faceuses(fus) = &shell.members {
                let owner = Owner::Entity(E::Shell(s));
                out.extend(fus.iter().map(|&fu| (owner, E::Faceuse(fu))));
            }
        }
        for (fu, faceuse) in b.faceuses().iter() {
            let owner = Owner::Entity(E::Faceuse(fu));
            out.extend(faceuse.loopuses.iter().map(|&lu| (owner, E::Loopuse(lu))));
        }
        for (f, face) in b.faces().iter() {
            let owner = Owner::Entity(E::Face(f));
            out.extend(face.loops.iter().map(|&l| (owner, E::Loop(l))));
        }
        for (e, edge) in b.edges().iter() {
            let owner = Owner::Entity(E::Edge(e));
            out.extend(edge.edgeuses.iter().map(|&eu| (owner, E::Edgeuse(eu))));
        }
        for (v, vertex) in b.vertices().iter() {
            let owner = Owner::Entity(E::Vertex(v));
            out.extend(
                vertex
                    .vertexuses
                    .iter()
                    .map(|&vu| (owner, E::Vertexuse(vu))),
            );
        }
        out
    }

    #[test]
    fn one_edge_at_a_busy_vertex_uses_indexed_membership() {
        let mut k = crate::kernel::Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            1.0,
            2.0,
            3.0,
        )
        .unwrap();
        let e = b.edge_list()[0];
        let v = crate::topology::edge::vertices(&b, e, None)
            .unwrap()
            .into_iter()
            .flatten()
            .next()
            .unwrap();
        assert!(matches!(
            Index::for_local(&b, &[], &[e], &[v]),
            Index::Direct
        ));
        // Only exercise the selection rule. No geometric traversal is
        // needed to model the length of the apex's use list.
        let uses = &mut b.vertex_mut(v).unwrap().vertexuses;
        uses.resize(1024, uses[0]);
        assert!(matches!(
            Index::for_local(&b, &[], &[e], &[v]),
            Index::Full(_)
        ));
    }

    #[test]
    fn direct_lookup_matches_the_full_index_for_members_and_nonmembers() {
        let mut kernel = crate::kernel::Kernel::default();
        let body = crate::primitive::api_primitives::create_box(
            &mut kernel,
            crate::math::Point3::ZERO,
            1.0,
            2.0,
            3.0,
        )
        .unwrap();
        let full = Index::new(&body);
        assert!(matches!(full, Index::Full(_)), "expected a full index");
        let entries = pairs(&body);
        assert!(!entries.is_empty());
        for &(owner, _) in &entries {
            for &(_, member) in &entries {
                assert_eq!(
                    Index::Direct.contains(&body, owner, member),
                    full.contains(&body, owner, member),
                    "{owner:?} {member:?}"
                );
                assert_eq!(
                    full.contains(&body, owner, member),
                    entries.contains(&(owner, member)),
                    "{owner:?} {member:?}"
                );
            }
        }
    }
}
