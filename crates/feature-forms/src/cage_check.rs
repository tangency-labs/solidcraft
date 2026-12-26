//! The cage check: where a Form's control cage is irregular, which is where the evaluated surface
//! tends to ripple. Topology only, no geometry: it counts edges and face sides.
//!
//! The subdivision runs on the evaluator cage (`evaluator`): a refined Form's is its uniformly
//! refined base with the sculpted detail, an unrefined Form's is its cage. The user selects on the
//! logical cage (`logical`): its points are the evaluator's (a derived trim wall adds its own
//! after them), its faces are the cage faces, or a refined Form's leaves, whose sides may hold
//! the corners of finer neighbours. So:
//! - a **star point** is a point of the evaluator cage, beside a shown face, where other than four
//!   edges meet, or more than three on an open rim (three is regular there, two a corner).
//!   Subdivision keeps that count at every level, so this is where the surface is not regular.
//!   Its ID is the logical point's; one inside a dissolved region has no logical point;
//! - an **n-gon** is a cage face with other than four sides. Subdivision turns its middle into a
//!   star point. A refined Form's evaluator has only four-sided faces (its base must be quads), so
//!   it has none;
//! - a **T-point** is a logical point on the side of a logical face, where an edge of a finer
//!   neighbour ends: fewer logical edges meet there, counted before dissolved seams merged faces,
//!   than evaluator edges that border a shown face. Only refined Forms have them, and the surface
//!   stays regular there;
//! - a **free edge** is a logical edge of only one logical face: the open rims.
use super::{Cage, Result, bad};
use std::collections::{BTreeMap, BTreeSet};

/// A star point: its logical point, how many evaluator edges meet there, and whether it lies on
/// an open rim of the evaluator cage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StarPoint {
    pub vertex: usize,
    pub valence: usize,
    pub rim: bool,
}

/// A cage face with other than four sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NGon {
    pub face: usize,
    pub sides: usize,
}

/// What [`check`] found, each list sorted by its IDs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CageCheck {
    pub star_points: Vec<StarPoint>,
    pub n_gons: Vec<NGon>,
    pub t_points: Vec<usize>,
    /// Each as its two logical points, the smaller first.
    pub free_edges: Vec<[usize; 2]>,
    /// How many separate open rims the free edges make.
    pub open_rims: usize,
}

/// Checks a Form's cage: `evaluator` is the cage the subdivision runs on, `logical` the one the
/// user selects on (the same cage on an unrefined Form), and `owners` gives each evaluator face
/// the logical face that shows it, `None` for a deleted one (a refined Form's layout owners;
/// `None` when every evaluator face is shown). `unmerged` are the logical faces before dissolved
/// seams merged them and a boundary collapse made a triangle
/// ([`crate::hierarchy::Hierarchy::unmerged_faces`]): a merge or a collapse takes edges from a
/// point, a finer neighbour does not, so T-points are counted there. Empty logical face slots
/// (retired leaves) are skipped.
///
/// Star points are looked for at every evaluator point beside a shown face, so one inside a
/// dissolved region, which no logical face names, is counted too.
pub fn check(evaluator: &Cage, logical: &Cage, owners: Option<&[Option<usize>]>, unmerged: Option<&[Vec<usize>]>) -> Result<CageCheck> {
    let topology = evaluator.topology()?;
    if owners.is_some_and(|owners| owners.len() != evaluator.faces.len()) {
        return Err(bad("the layout does not name an owner for every evaluator face"));
    }
    let shown = |face: usize| owners.is_none_or(|owners| owners.get(face).is_some_and(Option::is_some));
    // Per evaluator point: its edges, whether one is on an open rim, and its edges beside a shown face.
    let mut evaluated = vec![(0_usize, false, 0_usize); evaluator.points.len()];
    for edge in &topology.edges {
        let visible = edge.faces.iter().any(|&face| shown(face));
        for vertex in [edge.a, edge.b] {
            let slot = evaluated.get_mut(vertex).ok_or_else(|| bad("invalid vertex"))?;
            slot.0 += 1;
            slot.1 |= edge.faces.len() == 1;
            slot.2 += usize::from(visible);
        }
    }
    let uses = crate::hierarchy::edge_uses(&logical.faces);
    // A point's logical edges, before dissolved seams or a collapse took some of them.
    let mut logical_valence: BTreeMap<usize, usize> = BTreeMap::new();
    for &(a, b) in crate::hierarchy::edge_uses(unmerged.unwrap_or(&logical.faces)).keys() {
        for vertex in [a, b] {
            *logical_valence.entry(vertex).or_default() += 1;
        }
    }
    let selectable: BTreeSet<usize> = uses.keys().flat_map(|&(a, b)| [a, b]).collect();
    // A point of a deleted region only (no edge beside a shown face) is not part of the Form.
    let star_points = evaluated
        .iter()
        .enumerate()
        .filter(|&(_, &(valence, rim, beside_shown))| beside_shown > 0 && if rim { valence > 3 } else { valence != 4 })
        .map(|(vertex, &(valence, rim, _))| StarPoint { vertex, valence, rim })
        .collect();
    let mut t_points = Vec::new();
    // Only points of a logical face, which a merge may have taken out; a trim wall's own points
    // have no evaluator point and are left out.
    for (&vertex, &edges) in &logical_valence {
        let Some(&(_, _, beside_shown)) = evaluated.get(vertex) else { continue };
        if selectable.contains(&vertex) && edges < beside_shown {
            t_points.push(vertex);
        }
    }
    let n_gons = if logical.faces == evaluator.faces {
        logical.faces.iter().enumerate().filter(|(_, face)| face.len() != 4).map(|(face, points)| NGon { face, sides: points.len() }).collect()
    } else if evaluator.faces.iter().any(|face| face.len() != 4) {
        return Err(bad("a refined cage has a face with other than four sides"));
    } else {
        Vec::new()
    };
    let free_edges: Vec<[usize; 2]> = uses.iter().filter(|(_, faces)| faces.len() == 1).map(|(&(a, b), _)| [a, b]).collect();
    Ok(CageCheck { star_points, n_gons, t_points, open_rims: rims(&free_edges), free_edges })
}

/// How many connected chains the edges make: on a manifold cage each open rim is one loop.
fn rims(edges: &[[usize; 2]]) -> usize {
    let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
    fn root(parent: &mut BTreeMap<usize, usize>, mut at: usize) -> usize {
        let mut path = Vec::new();
        while let Some(&up) = parent.get(&at).filter(|&&up| up != at) {
            path.push(at);
            at = up;
        }
        for step in path {
            parent.insert(step, at);
        }
        at
    }
    for &[a, b] in edges {
        parent.entry(a).or_insert(a);
        parent.entry(b).or_insert(b);
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent.insert(ra.max(rb), ra.min(rb));
        }
    }
    let points: BTreeSet<usize> = parent.keys().copied().collect();
    points.into_iter().filter(|&point| root(&mut parent, point) == point).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    /// A cage of these faces; the points' places do not matter to the check.
    fn cage(points: usize, faces: &[&[usize]]) -> Cage {
        let cage = Cage {
            points: (0..points).map(|i| Vec3::new(i as f64, (i * i) as f64, (i % 3) as f64)).collect(),
            faces: faces.iter().map(|face| face.to_vec()).collect(),
            ..Default::default()
        };
        cage.validate().unwrap();
        cage
    }

    #[test]
    fn a_box_has_eight_star_points_of_three_edges_and_nothing_else() {
        for spans in [1, 2, 3] {
            let cage = crate::primitive("box", 10.0, spans).unwrap();
            let found = check(&cage, &cage, None, None).unwrap();
            // Every corner of a box has three edges; every other point four.
            assert_eq!(found.star_points.len(), 8, "spans {spans}");
            assert!(found.star_points.iter().all(|star| star.valence == 3 && !star.rim));
            assert!(found.n_gons.is_empty() && found.t_points.is_empty() && found.free_edges.is_empty());
            assert_eq!(found.open_rims, 0);
        }
    }

    #[test]
    fn a_plane_has_its_rim_as_free_edges_and_no_star_point() {
        for spans in [1, 2, 3, 4] {
            let cage = crate::primitive("plane", 10.0, spans).unwrap();
            let found = check(&cage, &cage, None, None).unwrap();
            // The rim of n by n faces has 4n edges in one loop. Its corners have two edges, its
            // other points three, the points inside four: none is a star point.
            assert_eq!(found.free_edges.len(), 4 * spans, "spans {spans}");
            assert_eq!(found.open_rims, 1);
            assert!(found.star_points.is_empty() && found.n_gons.is_empty() && found.t_points.is_empty());
        }
    }

    #[test]
    fn a_triangle_and_pentagons_are_n_gons_and_their_points_star_points() {
        // A cube (bottom 0 3 2 1, top 4 5 x 6 round its corner x) with the corner x cut off: the
        // cut is the triangle 8, 7, 9 (7 on the edge to 5, 8 on the edge to 6, 9 on the edge to
        // 2), and the top, back and right faces become pentagons. All ten points have three edges.
        let cut = cage(10, &[&[0, 3, 2, 1], &[4, 5, 7, 8, 6], &[0, 1, 5, 4], &[3, 6, 8, 9, 2], &[0, 4, 6, 3], &[1, 2, 9, 7, 5], &[8, 7, 9]]);
        let found = check(&cut, &cut, None, None).unwrap();
        assert_eq!(found.star_points.len(), 10);
        assert!(found.star_points.iter().all(|star| star.valence == 3 && !star.rim));
        let n_gons: Vec<_> = found.n_gons.iter().map(|n| (n.face, n.sides)).collect();
        assert_eq!(n_gons, [(1, 5), (3, 5), (5, 5), (6, 3)]);
        assert!(found.free_edges.is_empty() && found.t_points.is_empty());

        // An open pentagon with a triangle on one side: six rim edges in one loop. The two
        // shared points have three edges, which is regular on a rim.
        let open = cage(6, &[&[0, 1, 2, 3, 4], &[2, 1, 5]]);
        let found = check(&open, &open, None, None).unwrap();
        let n_gons: Vec<_> = found.n_gons.iter().map(|n| (n.face, n.sides)).collect();
        assert_eq!(n_gons, [(0, 5), (1, 3)]);
        assert_eq!(found.free_edges, [[0, 1], [0, 4], [1, 5], [2, 3], [2, 5], [3, 4]]);
        assert_eq!(found.open_rims, 1);
        assert!(found.star_points.is_empty());
    }

    #[test]
    fn rim_points_with_more_than_three_edges_and_two_rims_are_found() {
        // A sheet of 3 by 2 quads:
        //   8  9 10 11
        //   4  5  6  7
        //   0  1  2  3
        let strip = cage(12, &[&[0, 1, 5, 4], &[1, 2, 6, 5], &[2, 3, 7, 6], &[4, 5, 9, 8], &[5, 6, 10, 9], &[6, 7, 11, 10]]);
        let found = check(&strip, &strip, None, None).unwrap();
        // A 3 by 2 sheet: points 5 and 6 inside have four edges, the rim points two or three.
        assert!(found.star_points.is_empty());
        assert_eq!(found.free_edges.len(), 10);
        // Without the face 5, 6, 10, 9 the points 5 and 6 are on the rim with four edges.
        let notch = cage(12, &[&[0, 1, 5, 4], &[1, 2, 6, 5], &[2, 3, 7, 6], &[4, 5, 9, 8], &[6, 7, 11, 10]]);
        let found = check(&notch, &notch, None, None).unwrap();
        let stars: Vec<_> = found.star_points.iter().map(|s| (s.vertex, s.valence, s.rim)).collect();
        assert_eq!(stars, [(5, 4, true), (6, 4, true)]);
        assert_eq!(found.open_rims, 1);
        // Two separate sheets are two rims.
        let two = cage(8, &[&[0, 1, 2, 3], &[4, 5, 6, 7]]);
        assert_eq!(check(&two, &two, None, None).unwrap().open_rims, 2);
    }

    #[test]
    fn a_pipe_branch_has_star_points_at_its_junction_and_its_caps() {
        use crate::pipe_network::{BranchSettings, EndShape, Network, PathEdge};
        let geometry = solidcraft_kernel::pipe_geometry().unwrap();
        let edge = |key: &str, to: Vec3| PathEdge { key: key.into(), points: vec![Vec3::ZERO, to * 10.0], tangents: [None; 2] };
        let network = Network::new(geometry, vec![edge("x", Vec3::X), edge("y", Vec3::Y), edge("z", Vec3::Z)]).unwrap();
        let settings: Vec<_> = (0..3).map(|chain| BranchSettings { chain, diameter: 2.0, samples: 2 }).collect();
        let pipe = network.build(geometry, &settings, 1, [EndShape::Soft; 2]).unwrap().cage;
        let found = check(&pipe, &pipe, None, None).unwrap();
        // At density 1 the junction is a cube of 4 by 4 quads a side whose eight corners have
        // three edges. Each of the three branches takes the middle 2 by 2 quads of one side and
        // joins its ring of eight points to the hole's rim: the hole's four corners keep their
        // four grid edges and get the branch's edge, five. Each free end has a cap of 2 by 2
        // quads whose four corners lie on the ring with two ring edges and the branch's edge,
        // three. Every other point has four.
        let count = |valence: usize| found.star_points.iter().filter(|star| star.valence == valence).count();
        assert_eq!((count(3), count(5), found.star_points.len()), (8 + 3 * 4, 3 * 4, 32));
        assert!(found.star_points.iter().all(|star| !star.rim));
        assert!(found.n_gons.is_empty() && found.t_points.is_empty() && found.free_edges.is_empty());
    }

    #[test]
    fn a_refined_face_has_t_points_where_its_new_edges_end_on_a_coarser_side() {
        use crate::hierarchy::Hierarchy;
        // A plane of 2 by 2 faces with one face split in 2 by 2: the new middle point has four
        // edges; of the four new side points the two on the rim have three, as a rim point
        // should, and the two beside the unsplit neighbours three of the four the evaluator has.
        let base = crate::primitive("plane", 10.0, 2).unwrap();
        let refined = Hierarchy::new(base).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let evaluator = refined.evaluate().unwrap();
        let (_, logical) = refined.surface(&evaluator, 0).unwrap();
        let owners = refined.layout().unwrap().owners;
        let found = check(&evaluator, &logical, Some(&owners), None).unwrap();
        assert_eq!(found.t_points.len(), 2);
        let ids: BTreeSet<usize> = logical.faces.iter().flatten().copied().collect();
        assert!(found.t_points.iter().all(|t| ids.contains(t)));
        // The rim: 8 sides, two of them split.
        assert_eq!(found.free_edges.len(), 10);
        assert_eq!(found.open_rims, 1);
        assert!(found.star_points.is_empty() && found.n_gons.is_empty());

        // A box with one face split: four T-points, one on each side of that face; the eight
        // corners stay star points of three edges.
        let base = crate::primitive("box", 10.0, 1).unwrap();
        let refined = Hierarchy::new(base).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let evaluator = refined.evaluate().unwrap();
        let (_, logical) = refined.surface(&evaluator, 0).unwrap();
        let owners = refined.layout().unwrap().owners;
        let found = check(&evaluator, &logical, Some(&owners), None).unwrap();
        assert_eq!(found.t_points.len(), 4);
        assert_eq!(found.star_points.len(), 8);
        assert!(found.star_points.iter().all(|star| star.valence == 3));
        assert!(found.free_edges.is_empty() && found.n_gons.is_empty());
    }

    #[test]
    fn a_deleted_leaf_leaves_a_rim_and_no_t_point() {
        use crate::hierarchy::Hierarchy;
        // The plane above, with the face diagonal to the split one deleted. Its evaluator cells
        // stay and are not shown: the two rim points beside it keep the two logical edges they
        // have, and only the two T-points of the split face remain.
        let base = crate::primitive("plane", 10.0, 2).unwrap();
        let corner = &base.faces[0];
        let diagonal = base.faces.iter().position(|face| face.iter().filter(|v| corner.contains(v)).count() == 1).unwrap();
        let refined = Hierarchy::new(base).unwrap().subdivide(&[0], [2, 2]).unwrap().delete_faces(&[diagonal]).unwrap();
        let evaluator = refined.evaluate().unwrap();
        let (_, logical) = refined.surface(&evaluator, 0).unwrap();
        let owners = refined.layout().unwrap().owners;
        let found = check(&evaluator, &logical, Some(&owners), None).unwrap();
        assert_eq!(found.t_points.len(), 2);
        // The rim: the 10 edges above, less the deleted face's two on the rim, and its two inner
        // sides, which are rim now.
        assert_eq!(found.free_edges.len(), 10);
        assert_eq!(found.open_rims, 1);
        // The evaluator has no rim round the deleted face: the middle point keeps its four edges,
        // and the plane's corner in the deleted face, which has two, is beside no shown face.
        assert!(found.star_points.is_empty());
        // Without the owners, the cells of the deleted face would count.
        assert_eq!(check(&evaluator, &logical, None, None).unwrap().t_points.len(), 4);
        assert!(check(&evaluator, &logical, Some(&owners[1..]), None).is_err());
    }

    /// What a hierarchy's check finds, with its layout owners and, with `unmerged`, its faces
    /// before dissolved seams or a collapse merged them.
    fn check_hierarchy(hierarchy: &crate::hierarchy::Hierarchy, unmerged: bool) -> (CageCheck, Cage) {
        let evaluator = hierarchy.evaluate().unwrap();
        let (_, logical) = hierarchy.surface(&evaluator, 0).unwrap();
        let owners = hierarchy.layout().unwrap().owners;
        let faces = if unmerged { hierarchy.unmerged_faces().unwrap() } else { None };
        (check(&evaluator, &logical, Some(&owners), faces.as_deref()).unwrap(), logical)
    }

    #[test]
    fn a_dissolved_edge_leaves_no_t_point_at_its_ends() {
        use crate::hierarchy::Hierarchy;
        // A box of 2 by 2 faces a side, never refined. The edge from a side's middle to the middle
        // of one of its sides has four edges at both ends. Dissolved, each end keeps three logical
        // edges of the four in the evaluator; before the merge it had four, so neither is a
        // T-point. The eight corners stay the only star points.
        let base = crate::primitive("box", 10.0, 2).unwrap();
        let uses = crate::hierarchy::edge_uses(&base.faces);
        let mut valence = vec![0_usize; base.points.len()];
        for &(a, b) in uses.keys() {
            valence[a] += 1;
            valence[b] += 1;
        }
        let &(a, b) = uses.keys().find(|&&(a, b)| valence[a] == 4 && valence[b] == 4).unwrap();
        let dissolved = Hierarchy::new(base).unwrap().dissolve_edges(&[[a, b]]).unwrap();
        assert_eq!(dissolved.dissolved_edges, [[a.min(b), a.max(b)]]);
        let (found, _) = check_hierarchy(&dissolved, true);
        assert!(found.t_points.is_empty(), "{:?}", found.t_points);
        assert_eq!(found.star_points.len(), 8);
        assert!(found.n_gons.is_empty() && found.free_edges.is_empty());
        // Counted on the merged faces, both ends would be taken for T-points.
        let (found, _) = check_hierarchy(&dissolved, false);
        assert_eq!(found.t_points, [a.min(b), a.max(b)]);
    }

    #[test]
    fn a_quad_cap_with_a_dissolved_edge_makes_no_t_point() {
        use crate::hierarchy::Hierarchy;
        // A box of 2 by 2 faces a side with one face split 2 by 2 that does not touch face 0: a
        // T-point in the middle of each of its four sides, since all four neighbours are whole.
        // Face 0 is deleted and its hole closed by a quad cap. With a dissolved edge the
        // T-points are counted on the faces before dissolving, which leave the cap out; every
        // side of a cap is a whole side of the face beside it, so its edges are all there. Then
        // one edge is dissolved between two faces that are not the split face and touch the cap
        // at no point (Dissolve refuses to change the faces a cap side borders). That leaves
        // every face round the split one whole, so the T-points must be the same four, and
        // neither end of the dissolved edge one of them.
        let base = crate::primitive("box", 10.0, 2).unwrap();
        let removed = base.faces[0].clone();
        let apart = |face: usize| base.faces[face].iter().all(|v| !removed.contains(v));
        let split = (0..base.faces.len()).find(|&face| apart(face)).unwrap();
        let mut capped = Hierarchy::new(base.clone()).unwrap().subdivide(&[split], [2, 2]).unwrap().delete_faces(&[0]).unwrap();
        capped.reserve_quad_cap(&[[removed[0], removed[1]]], &[]).unwrap();
        let (before, _) = check_hierarchy(&capped, true);
        assert_eq!(before.t_points.len(), 4);
        assert!(before.free_edges.is_empty());
        let edge = crate::hierarchy::edge_uses(&base.faces)
            .into_iter()
            .find(|(_, faces)| faces.iter().all(|&face| face != split && apart(face)))
            .map(|((a, b), _)| [a, b])
            .unwrap();
        let dissolved = capped.dissolve_edges(&[edge]).unwrap();
        assert!(dissolved.has_quad_cap());
        let (after, _) = check_hierarchy(&dissolved, true);
        assert_eq!(after.t_points, before.t_points, "dissolved {edge:?}");
        assert!(!after.t_points.iter().any(|t| edge.contains(t)));
        assert_eq!(after.star_points.len(), 8);
        assert!(after.free_edges.is_empty());

        // A cap side cannot run past a T-point: next to a split face the opening has five
        // logical sides, and the cap is refused.
        let beside = (1..base.faces.len()).find(|&face| base.faces[face].contains(&removed[0]) && base.faces[face].contains(&removed[1])).unwrap();
        let mut opening = Hierarchy::new(base.clone()).unwrap().subdivide(&[beside], [2, 2]).unwrap().delete_faces(&[0]).unwrap();
        assert!(opening.reserve_quad_cap(&[], &[removed[0]]).is_err());
    }

    #[test]
    fn a_boundary_collapse_makes_no_t_point() {
        use crate::hierarchy::Hierarchy;
        // A plane of one face split in two, and one half in two again: three faces side by side,
        // each from the top rim to the bottom one, so no point of any face lies on the side of
        // another and there is no T-point. Then the free side of face 1 is collapsed to its
        // middle: the face becomes a triangle whose tip is that middle point. The tip has two
        // logical edges, where the cage the subdivision runs on has three (up and down the rim and
        // one inward), but it is a corner of the triangle, not a point on the side of a face: still
        // no T-point. The collapsed side's two free edges become the triangle's two, one fewer.
        let mut plane =
            Hierarchy::new(crate::primitive("plane", 8.0, 1).unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap().subdivide(&[2], [2, 1]).unwrap();
        let (before, _) = check_hierarchy(&plane, true);
        assert!(before.t_points.is_empty(), "{:?}", before.t_points);
        assert!(before.star_points.is_empty());
        assert_eq!(before.open_rims, 1);
        let quad = plane.layout().unwrap().faces[1].clone();
        plane.reserve_boundary_collapse([quad[3], quad[0]]).unwrap();
        let tip = plane.layout().unwrap().collapse.unwrap().point;
        let (after, logical) = check_hierarchy(&plane, true);
        assert!(logical.faces.iter().any(|face| face.len() == 3 && face.contains(&tip)));
        assert!(after.t_points.is_empty(), "{:?}", after.t_points);
        assert!(after.star_points.is_empty());
        assert_eq!(after.free_edges.len() + 1, before.free_edges.len());
        assert_eq!(after.open_rims, 1);
    }

    #[test]
    fn a_star_point_inside_a_dissolved_region_is_counted() {
        use crate::hierarchy::Hierarchy;
        // A cube of one face a side. Dissolving two of the three edges at a corner merges its
        // three faces into one region round it: the corner leaves the logical faces, but it still
        // has three edges in the cage the subdivision runs on, so the cube keeps 8 star points.
        let base = crate::primitive("box", 10.0, 1).unwrap();
        let corner = 0;
        let edges: Vec<[usize; 2]> =
            crate::hierarchy::edge_uses(&base.faces).into_keys().filter(|&(a, b)| a == corner || b == corner).take(2).map(|(a, b)| [a, b]).collect();
        let dissolved = Hierarchy::new(base).unwrap().dissolve_edges(&edges).unwrap();
        let (found, logical) = check_hierarchy(&dissolved, true);
        assert!(!logical.faces.iter().flatten().any(|&v| v == corner));
        assert_eq!(found.star_points.len(), 8);
        assert!(found.star_points.iter().any(|star| star.vertex == corner && star.valence == 3));
        // The third edge at the corner left the logical faces with it. Its other end has three
        // edges before the merge as after it in the evaluator: no T-point anywhere.
        assert!(found.t_points.is_empty(), "{:?}", found.t_points);
        // Counted on the merged faces, that end and the far ends of the two dissolved edges keep
        // fewer edges than the evaluator has.
        assert!(!check_hierarchy(&dissolved, false).0.t_points.is_empty());
    }
}
