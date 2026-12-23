//! Bridge and Weld on a cage with a symmetry. The copies of the picked points get the same edit, so
//! the cage has the symmetry afterwards too; where the picks and their copies meet, the edit is one
//! that is its own copy.
use super::symmetry::{PARTNER_TOLERANCE, Symmetry, canonical_cycle};
use super::topology_tools::bridge_faces;
use super::{Cage, Result, bad};
use cad_geom::symmetry::SymmetryMap;
use std::collections::{BTreeMap, BTreeSet};

/// `points` and their copies, from partner to partner: one set per step of the symmetry.
fn copies(points: &BTreeSet<usize>, symmetry: &Symmetry) -> Result<Vec<BTreeSet<usize>>> {
    let mut out = vec![points.clone()];
    for _ in 1..symmetry.order() {
        let next = out.last().unwrap_or(points).iter().map(|&v| symmetry.image(v)).collect::<Result<_>>()?;
        out.push(next);
    }
    Ok(out)
}

/// `faces` one step further ([`Symmetry::face_image`]).
fn images(faces: &[Vec<usize>], symmetry: &Symmetry) -> Result<Vec<Vec<usize>>> {
    faces.iter().map(|face| symmetry.face_image(face)).collect()
}

/// Whether `faces` are their own copies.
fn own_copies(faces: &[Vec<usize>], symmetry: &Symmetry) -> Result<bool> {
    let cycles = |faces: &[Vec<usize>]| faces.iter().cloned().map(canonical_cycle).collect::<Result<BTreeSet<_>>>();
    Ok(cycles(faces)? == cycles(&images(faces, symmetry)?)?)
}

/// Whether `points` lie on one side of the mirror plane. A point on the plane, to the tolerance
/// partners are found with, counts for either side. Around an axis there are no sides.
///
/// An edit that reaches from one side to the other, on points that are not partners, passes
/// through the plane where its mirror image does: the two would cross there.
fn one_side(cage: &Cage, points: impl IntoIterator<Item = usize>, map: &SymmetryMap) -> Result<bool> {
    let SymmetryMap::Mirror(plane) = map else { return Ok(true) };
    let (mut before, mut behind) = (false, false);
    for vertex in points {
        let height = plane.height(cage.point(vertex)?);
        before |= height > PARTNER_TOLERANCE;
        behind |= height < -PARTNER_TOLERANCE;
    }
    Ok(!(before && behind))
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Cage {
    /// [`Cage::weld_with_map`] on a cage with `symmetry`. The copies of the picked points are welded
    /// as well, each group where the symmetry puts the first group's centroid. Picked points that
    /// meet their own copies (a point and its partner, a point on the plane or the axis with one
    /// beside it) are welded with all their copies into one point on the plane or the axis. Points
    /// on both sides of a mirror plane that are not partners are refused: the weld and its mirror
    /// image would cross in the plane.
    pub fn weld_symmetric_with_map(&self, selected: &[usize], symmetry: &Symmetry) -> Result<(Self, BTreeMap<usize, usize>)> {
        self.validate()?;
        symmetry.validate(self)?;
        let map = symmetry.map()?;
        let picked = self.weld_selection(selected)?;
        let copies = copies(&picked, symmetry)?;
        // The steps after which the picked points meet themselves again.
        let meeting = copies.iter().enumerate().skip(1).filter(|(_, copy)| !copy.is_disjoint(&picked)).map(|(steps, _)| steps);
        let groups = match meeting.fold(symmetry.order(), gcd) {
            // Every copy on its own.
            apart if apart == symmetry.order() => {
                if !one_side(self, picked.iter().copied(), &map)? {
                    return Err(bad("with mirror symmetry, Collapse points takes points on one side of the plane, or points together with their \
                                    mirror images"));
                }
                let centre = self.weld_centre(&picked)?;
                copies.into_iter().enumerate().map(|(steps, copy)| (copy, map.point(centre, steps))).collect()
            }
            1 => {
                let all: BTreeSet<usize> = copies.into_iter().flatten().collect();
                let centre = map.project(self.weld_centre(&all)?);
                vec![(all, centre)]
            }
            // Only around an axis: opposite points, say, of four sectors. Each such group would end
            // on the axis, in the same place as the next one.
            _ => {
                return Err(bad("the selected points and their copies around the axis would be welded into several points in one place; \
                                select points of one sector, or points whose copies all meet"));
            }
        };
        let (welded, kept) = self.weld_groups_with_map(&groups)?;
        // The partners are found again by position, which two points in one place do not allow.
        if symmetry.rederive(&welded).is_err() {
            return Err(bad("with symmetry on, a welded point cannot lie where another point of the Form lies; weld that point with the others"));
        }
        Ok((welded, kept))
    }

    /// [`Cage::bridge_transition`] on a cage with `symmetry`. Two boundaries whose copies are other
    /// boundaries are bridged, and so is every copy of the pair. Two boundaries that are their own
    /// copies, or each other's, get the shortest bridge that is its own copy: between a boundary and
    /// its mirror image that is the one from each point to its partner. Two boundaries on different
    /// sides of a mirror plane that are not each other's image are refused: the bridge and its
    /// mirror image would cross in the plane. Around an axis no such rule tells whether a bridge
    /// crosses its copies, so boundaries far apart around it are bridged as picked.
    pub fn bridge_symmetric(&self, vertices: [usize; 2], allow_unequal: bool, symmetry: &Symmetry) -> Result<Self> {
        symmetry.validate(self)?;
        let map = symmetry.map()?;
        let mirror = matches!(map, SymmetryMap::Mirror(_));
        let (a, mut b) = self.bridge_loops(vertices, allow_unequal)?;
        let around = [copies(&a.iter().copied().collect(), symmetry)?, copies(&b.iter().copied().collect(), symmetry)?];
        let own = |copies: &[BTreeSet<usize>]| copies.iter().all(|copy| Some(copy) == copies.first());
        let swapped = symmetry.order() == 2 && around[0].get(1) == around[1].first();
        if swapped || (own(&around[0]) && own(&around[1])) {
            for shift in self.bridge_shifts(&a, &b)? {
                let mut turned = b.clone();
                turned.rotate_left(shift);
                let faces = bridge_faces(&a, &turned);
                if own_copies(&faces, symmetry)? {
                    return self.with_faces(faces);
                }
            }
            return Err(bad("no bridge between these two boundaries has the Form's symmetry; turn symmetry off to bridge them"));
        }
        let boundaries: BTreeSet<&BTreeSet<usize>> = around.iter().flatten().collect();
        if boundaries.len() != 2 * symmetry.order() || !one_side(self, a.iter().chain(&b).copied(), &map)? {
            return Err(bad(if mirror {
                "with mirror symmetry, Bridge takes two boundaries on one side of the mirror plane (their mirror images are bridged too), a \
                 boundary and its mirror image, or two boundaries that are each their own mirror image"
            } else {
                "with circular symmetry, Bridge takes two boundaries of one sector (their copies are bridged too) or two boundaries around the axis"
            }));
        }
        let shift = self.bridge_shifts(&a, &b)?.first().copied().ok_or_else(|| bad("empty bridge boundary"))?;
        b.rotate_left(shift);
        let mut copy = bridge_faces(&a, &b);
        let mut faces = copy.clone();
        for _ in 1..symmetry.order() {
            copy = images(&copy, symmetry)?;
            faces.extend(copy.iter().cloned());
        }
        self.with_faces(faces)
    }
}

#[cfg(test)]
mod tests {
    use super::super::primitives::Parameters;
    use super::*;
    use cad_geom::symmetry::{CircularAxis, MirrorPlane};
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    /// One quad per plate, each on its own four points: plate `p` has the points `4 p .. 4 p + 4`.
    fn plates(plates: &[[[f64; 3]; 4]]) -> Cage {
        let points = plates.iter().flatten().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
        let cage = Cage { points, faces: (0..plates.len()).map(|p| (4 * p..4 * p + 4).collect()).collect(), ..Default::default() };
        cage.validate().unwrap();
        cage
    }
    fn quarter_turns(cage: &Cage) -> Symmetry {
        let turn = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 4).unwrap());
        let symmetry = Symmetry::of(turn, Vec::new()).rederive(cage).unwrap();
        symmetry.validate_reflection(cage).unwrap();
        symmetry
    }
    fn mirror_x(cage: &Cage) -> Symmetry {
        let symmetry = Symmetry::new(cage, 0).unwrap();
        symmetry.validate_reflection(cage).unwrap();
        symmetry
    }
    fn at(cage: &Cage, x: f64, y: f64, z: f64) -> usize {
        cage.points.iter().position(|p| p.dist(Vec3::new(x, y, z)) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}, {z}"))
    }
    /// The result has the symmetry with the partners where the map puts them, to 1e-9 mm.
    fn symmetric(cage: &Cage, symmetry: &Symmetry) -> Symmetry {
        let found = symmetry.rederive(cage).unwrap();
        found.validate_reflection(cage).unwrap();
        for (i, &j) in found.partners.iter().enumerate() {
            assert!(found.reflect(cage.points[i]).dist(cage.points[j]) < 1e-9);
        }
        found
    }
    fn refusal<T>(result: Result<T>) -> String {
        result.err().expect("refused").0
    }
    /// A plate on top, 10 mm wide and seen from above, and the one below it seen from below.
    fn top(x: f64, y: f64, half: f64) -> [[f64; 3]; 4] {
        [[x - half, y - half, 10.0], [x + half, y - half, 10.0], [x + half, y + half, 10.0], [x - half, y + half, 10.0]]
    }
    fn bottom(x: f64, y: f64, half: f64) -> [[f64; 3]; 4] {
        [[x - half, y - half, -10.0], [x - half, y + half, -10.0], [x + half, y + half, -10.0], [x + half, y - half, -10.0]]
    }
    /// A plate's mirror image about YZ: the mirrored points in the reverse order.
    fn mirrored(plate: [[f64; 3]; 4]) -> [[f64; 3]; 4] {
        let [a, b, c, d] = plate.map(|[x, y, z]| [-x, y, z]);
        [d, c, b, a]
    }
    /// A plate a quarter turn further about Z: (x, y) goes to (-y, x), in the same order.
    fn turned(plate: [[f64; 3]; 4]) -> [[f64; 3]; 4] {
        plate.map(|[x, y, z]| [-y, x, z])
    }

    /// Two plates right of the mirror plane, at x = 5..15, and their images at x = -15..-5. The
    /// bridge between the right two joins each top point to the point 20 mm below it, with the
    /// faces [1, 0, 4, 7], [2, 1, 7, 6], [3, 2, 6, 5] and [0, 3, 5, 4]. The left bridge is those
    /// faces on the partners (0 with 11, 1 with 10, 2 with 9, 3 with 8, 4 with 15, 5 with 14, 6 with
    /// 13, 7 with 12), turned over: two closed boxes of 8 points and 6 faces each. A bridge from a
    /// right plate to a left one that is not its image is refused: it and its image, between the
    /// other two plates, would pass through the plane in the same place.
    #[test]
    fn a_bridge_beside_the_mirror_plane_is_built_on_the_other_side_too() {
        let cage = plates(&[top(10.0, 0.0, 5.0), bottom(10.0, 0.0, 5.0), mirrored(top(10.0, 0.0, 5.0)), mirrored(bottom(10.0, 0.0, 5.0))]);
        let symmetry = mirror_x(&cage);
        assert_eq!(symmetry.partners, [11, 10, 9, 8, 15, 14, 13, 12, 3, 2, 1, 0, 7, 6, 5, 4]);
        for picks in [[0, 4], [6, 2], [9, 14]] {
            let bridged = cage.bridge_symmetric(picks, false, &symmetry).unwrap();
            assert_eq!((bridged.points.len(), bridged.faces.len()), (16, 12));
            assert!(bridged.boundary_loops().unwrap().is_empty());
            assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
            let faces: BTreeSet<_> = bridged.faces[4..].iter().cloned().map(|face| canonical_cycle(face).unwrap()).collect();
            let expected =
                [[0, 4, 7, 1], [1, 7, 6, 2], [2, 6, 5, 3], [0, 3, 5, 4], [10, 12, 15, 11], [9, 13, 12, 10], [8, 14, 13, 9], [8, 11, 15, 14]];
            assert_eq!(faces, expected.into_iter().map(|face| face.to_vec()).collect());
        }
        // Without symmetry the same picks bridge the right pair only.
        assert_eq!(cage.bridge([0, 4]).unwrap().faces.len(), 8);
        // In the order the copies are made: the bridge, then its image.
        let bridged = cage.bridge_symmetric([0, 4], false, &symmetry).unwrap();
        assert_eq!(bridged.faces[4..8], [vec![1, 0, 4, 7], vec![2, 1, 7, 6], vec![3, 2, 6, 5], vec![0, 3, 5, 4]]);
        assert_eq!(bridged.faces[8..], [vec![12, 15, 11, 10], vec![13, 12, 10, 9], vec![14, 13, 9, 8], vec![15, 14, 8, 11]]);
        // Top right to bottom left, and bottom right to top left: across the plane, not to the image.
        assert_eq!(cage.bridge([0, 12]).unwrap().faces.len(), 8);
        for picks in [[0, 12], [4, 8]] {
            let message = refusal(cage.bridge_symmetric(picks, false, &symmetry));
            assert!(message.contains("with mirror symmetry, Bridge takes two boundaries on one side of the mirror plane"), "{message}");
        }
    }

    /// Mirror about YZ. Of the plate's corners, 0 lies on the plane and 2 a micrometre right of it,
    /// within the 2 micrometres partners are found with; 1 lies right of the plane and 3 left of it.
    #[test]
    fn points_on_the_mirror_plane_count_for_either_side() {
        let cage = plates(&[[[0.0, -5.0, 0.0], [10.0, -5.0, 0.0], [1e-6, 5.0, 0.0], [-10.0, 5.0, 0.0]]]);
        let mirror = SymmetryMap::Mirror(MirrorPlane::new(Vec3::X, 0.0).unwrap());
        let sides =
            [(vec![0, 1], true), (vec![0, 3], true), (vec![0, 2, 3], true), (vec![1, 2], true), (vec![1, 3], false), (vec![0, 1, 2, 3], false)];
        for (points, expected) in sides {
            assert_eq!(one_side(&cage, points.iter().copied(), &mirror).unwrap(), expected, "{points:?}");
        }
        let turn = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 4).unwrap());
        assert!(one_side(&cage, [1, 3], &turn).unwrap());
    }

    /// Two plates lying in the mirror plane, facing opposite ways: every point is its own partner,
    /// so each face is its own image as it is, not turned over. The bridge between them is the one
    /// without symmetry, a closed skin of 8 points and 6 faces.
    #[test]
    fn a_bridge_in_the_mirror_plane_is_its_own_image() {
        let cage = plates(&[
            [[0.0, -5.0, 5.0], [0.0, 5.0, 5.0], [0.0, 5.0, 15.0], [0.0, -5.0, 15.0]],
            [[0.0, -5.0, -15.0], [0.0, -5.0, -5.0], [0.0, 5.0, -5.0], [0.0, 5.0, -15.0]],
        ]);
        let symmetry = mirror_x(&cage);
        assert_eq!(symmetry.partners, [0, 1, 2, 3, 4, 5, 6, 7]);
        let bridged = cage.bridge_symmetric([0, 4], false, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (8, 6));
        assert_eq!(bridged, cage.bridge([0, 4]).unwrap());
        symmetric(&bridged, &symmetry);
    }

    /// A plate at x = 10 facing +X and its image at x = -10: 0 with 7, 1 with 6, 2 with 5, 3 with
    /// 4. The bridge across the plane joins each point to its partner and closes a box of 8 points
    /// and 6 faces. Its face below, [1, 0, 7, 6], runs (10, 5, -5), (10, -5, -5), (-10, -5, -5),
    /// (-10, 5, -5): clockwise from above, so it faces down.
    #[test]
    fn a_bridge_across_the_mirror_plane_joins_each_point_to_its_partner() {
        let right = [[10.0, -5.0, -5.0], [10.0, 5.0, -5.0], [10.0, 5.0, 5.0], [10.0, -5.0, 5.0]];
        let cage = plates(&[right, mirrored(right)]);
        let symmetry = mirror_x(&cage);
        assert_eq!(symmetry.partners, [7, 6, 5, 4, 3, 2, 1, 0]);
        for picks in [[0, 4], [5, 3]] {
            let bridged = cage.bridge_symmetric(picks, false, &symmetry).unwrap();
            assert_eq!((bridged.points.len(), bridged.faces.len()), (8, 6));
            assert!(bridged.boundary_loops().unwrap().is_empty());
            assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
            let faces: BTreeSet<_> = bridged.faces[2..].iter().cloned().map(|face| canonical_cycle(face).unwrap()).collect();
            assert_eq!(faces, [[0, 7, 6, 1], [1, 6, 5, 2], [2, 5, 4, 3], [0, 3, 4, 7]].into_iter().map(|face| face.to_vec()).collect());
        }
    }

    /// A plate above and one below, both across the mirror plane: the straight bridge is its own
    /// image and makes the 20 mm cube. Turned by 45 degrees, the lower plate has two points on the
    /// plane and the upper one none, so no bridge is its own image. A plate beside the plane
    /// cannot go to one across it: its image would need the same boundary.
    #[test]
    fn a_bridge_between_boundaries_across_the_mirror_plane_is_its_own_image_or_refused() {
        let cage = plates(&[top(0.0, 0.0, 10.0), bottom(0.0, 0.0, 10.0)]);
        let symmetry = mirror_x(&cage);
        assert_eq!(symmetry.partners, [1, 0, 3, 2, 7, 6, 5, 4]);
        let bridged = cage.bridge_symmetric([0, 4], false, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (8, 6));
        assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
        assert_eq!(bridged, cage.bridge([0, 4]).unwrap());
        let edges: BTreeSet<_> = bridged.edges().unwrap().into_iter().collect();
        assert!([[0, 4], [1, 7], [2, 6], [3, 5]].iter().all(|edge| edges.contains(edge)));

        let diamond = [[0.0, -14.0, -10.0], [-14.0, 0.0, -10.0], [0.0, 14.0, -10.0], [14.0, 0.0, -10.0]];
        let turned = plates(&[top(0.0, 0.0, 10.0), diamond]);
        let symmetry = mirror_x(&turned);
        assert_eq!(symmetry.partners, [1, 0, 3, 2, 4, 7, 6, 5]);
        turned.bridge([0, 4]).unwrap();
        assert!(
            refusal(turned.bridge_symmetric([0, 4], false, &symmetry)).contains("no bridge between these two boundaries has the Form's symmetry")
        );

        let mixed = plates(&[top(0.0, 0.0, 4.0), bottom(10.0, 0.0, 4.0), mirrored(bottom(10.0, 0.0, 4.0))]);
        let symmetry = mirror_x(&mixed);
        assert!(
            refusal(mixed.bridge_symmetric([0, 4], false, &symmetry))
                .contains("with mirror symmetry, Bridge takes two boundaries on one side of the mirror plane")
        );
    }

    /// Four sectors about Z. A plate above and one below in each sector: the bridge of one pair is
    /// built in every sector, on the points 8 further per quarter turn and not turned over, which
    /// closes four boxes. Two plates around the axis get the one bridge that is its own copy. A
    /// plate around the axis cannot go to one of a sector.
    #[test]
    fn a_bridge_in_one_sector_is_built_in_every_sector() {
        let mut sectors = vec![top(10.0, 10.0, 5.0), bottom(10.0, 10.0, 5.0)];
        for _ in 1..4 {
            sectors.extend([turned(sectors[sectors.len() - 2]), turned(sectors[sectors.len() - 1])]);
        }
        let cage = plates(&sectors);
        let symmetry = quarter_turns(&cage);
        assert_eq!(symmetry.partners, (0..32).map(|v| (v + 8) % 32).collect::<Vec<_>>());
        let bridged = cage.bridge_symmetric([0, 4], false, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (32, 24));
        assert!(bridged.boundary_loops().unwrap().is_empty());
        assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
        for (sector, faces) in bridged.faces[8..].chunks(4).enumerate() {
            let own = [[1, 0, 4, 7], [2, 1, 7, 6], [3, 2, 6, 5], [0, 3, 5, 4]].map(|face| face.map(|v| v + 8 * sector).to_vec());
            assert_eq!(faces, own);
        }

        let around = plates(&[top(0.0, 0.0, 10.0), bottom(0.0, 0.0, 10.0)]);
        let symmetry = quarter_turns(&around);
        let bridged = around.bridge_symmetric([0, 4], false, &symmetry).unwrap();
        assert_eq!(bridged, around.bridge([0, 4]).unwrap());
        symmetric(&bridged, &symmetry);

        let mut mixed = vec![top(0.0, 0.0, 2.0), bottom(10.0, 10.0, 2.0)];
        for _ in 1..4 {
            mixed.push(turned(mixed[mixed.len() - 1]));
        }
        let mixed = plates(&mixed);
        let symmetry = quarter_turns(&mixed);
        assert!(
            refusal(mixed.bridge_symmetric([0, 4], false, &symmetry)).contains("with circular symmetry, Bridge takes two boundaries of one sector")
        );
    }

    /// A 40 x 20 x 20 mm box of 4 x 1 x 1 segments, mirrored about YZ: 20 points, 18 faces. Welding
    /// the top front points at x = 10 and x = 20 puts one point at x = 15 and welds their partners
    /// at x = -15: 18 points, and the top and the front face of each end segment are triangles.
    #[test]
    fn a_weld_beside_the_mirror_plane_is_made_on_the_other_side_too() {
        let cage = Parameters { dimensions: [40.0, 20.0, 20.0], segments: [4, 1, 1], ..Default::default() }.build().unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (20, 18));
        let symmetry = mirror_x(&cage);
        let picks = [at(&cage, 10.0, -10.0, 10.0), at(&cage, 20.0, -10.0, 10.0)];
        let (welded, kept) = cage.weld_symmetric_with_map(&picks, &symmetry).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (18, 18));
        assert_eq!(welded.faces.iter().filter(|face| face.len() == 3).count(), 4);
        let (right, left) = (at(&welded, 15.0, -10.0, 10.0), at(&welded, -15.0, -10.0, 10.0));
        assert_eq!(symmetric(&welded, &symmetry).partners[right], left);
        assert!(welded.points.iter().all(|p| p.x.abs() <= 20.0 && !(p.y == -10.0 && p.z == 10.0 && [10.0, 20.0].contains(&p.x.abs()))));
        // Each group lives on in its lowest point; the other one is gone.
        let partners = picks.map(|v| symmetry.partners[v]);
        for group in [picks, partners] {
            let [low, high] = [group[0].min(group[1]), group[0].max(group[1])];
            assert!(kept.contains_key(&low) && !kept.contains_key(&high));
        }
        assert_eq!(kept.len(), 18);
        // The picks on the other side give the same cage.
        assert_eq!(cage.weld_symmetric_with_map(&partners, &symmetry).unwrap().0, welded);
        // Without symmetry only the picked side is welded.
        assert_eq!(cage.weld(&picks).unwrap().points.len(), 19);
        // A point right of the plane with one left of it that is not its partner: the weld and its
        // image would cross in the plane. The reason is given, ahead of the cage's own checks.
        let message = refusal(cage.weld_symmetric_with_map(&[picks[0], at(&cage, -20.0, -10.0, 10.0)], &symmetry));
        assert!(message.contains("Collapse points takes points on one side of the plane"), "{message}");
    }

    /// Points that meet their own mirror image end on the plane. In a 60 x 20 x 20 mm box of
    /// 3 x 1 x 1 segments the top front points at x = 10 and x = -10 are partners: welded, they are
    /// one point at x = 0, and 15 of 16 points stay. In the box of 4 segments the point on the
    /// plane, welded with its neighbour at x = 10, takes the neighbour's partner at x = -10 along:
    /// 18 of 20 points stay. A welded point that would lie where another point is, is refused: the
    /// partners are found by position.
    #[test]
    fn a_weld_that_meets_its_mirror_image_ends_on_the_plane() {
        let cage = Parameters { dimensions: [60.0, 20.0, 20.0], segments: [3, 1, 1], ..Default::default() }.build().unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (16, 14));
        let symmetry = mirror_x(&cage);
        let picks = [at(&cage, 10.0, -10.0, 10.0), at(&cage, -10.0, -10.0, 10.0)];
        let (welded, _) = cage.weld_symmetric_with_map(&picks, &symmetry).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (15, 14));
        assert_eq!(welded.faces.iter().filter(|face| face.len() == 3).count(), 2);
        let on_plane = at(&welded, 0.0, -10.0, 10.0);
        assert_eq!(symmetric(&welded, &symmetry).partners[on_plane], on_plane);

        let cage = Parameters { dimensions: [40.0, 20.0, 20.0], segments: [4, 1, 1], ..Default::default() }.build().unwrap();
        let symmetry = mirror_x(&cage);
        let (middle, right, left) = (at(&cage, 0.0, -10.0, 10.0), at(&cage, 10.0, -10.0, 10.0), at(&cage, -10.0, -10.0, 10.0));
        let (welded, _) = cage.weld_symmetric_with_map(&[middle, right], &symmetry).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (18, 18));
        assert_eq!(welded.faces.iter().filter(|face| face.len() == 3).count(), 4);
        let on_plane = at(&welded, 0.0, -10.0, 10.0);
        assert_eq!(symmetric(&welded, &symmetry).partners[on_plane], on_plane);
        assert!(welded.points.iter().all(|p| !(p.y == -10.0 && p.z == 10.0 && p.x.abs() == 10.0)));
        // All three picked give the same cage.
        assert_eq!(cage.weld_symmetric_with_map(&[left, middle, right], &symmetry).unwrap().0, welded);
        // The two neighbours without the point between them: the edges from the welded point to
        // that point would carry four faces each.
        assert!(cage.weld_symmetric_with_map(&[left, right], &symmetry).is_err());
        // Two plates across the plane; a corner of the second lies midway between two partners.
        let apart = plates(&[
            [[-10.0, -5.0, 0.0], [10.0, -5.0, 0.0], [10.0, 5.0, 0.0], [-10.0, 5.0, 0.0]],
            [[0.0, -5.0, 0.0], [-3.0, -9.0, 0.0], [0.0, -12.0, 0.0], [3.0, -9.0, 0.0]],
        ]);
        let symmetry = mirror_x(&apart);
        assert_eq!(symmetry.partners, [1, 0, 3, 2, 4, 7, 6, 5]);
        let message = refusal(apart.weld_symmetric_with_map(&[0, 1], &symmetry));
        assert!(message.contains("a welded point cannot lie where another point of the Form lies"), "{message}");
        assert_eq!(apart.weld(&[0, 1]).unwrap().points.len(), 7);
    }

    /// Four sectors about Z. On a 40 mm box of 2 x 2 x 2 segments (26 points, 24 faces) the top
    /// centre, on the axis, welded with the middle of a top edge takes all four edge middles along:
    /// 22 points, and the four top faces are gone. Two opposite edge middles would become one
    /// point on the axis, and their copies another one in the same place. On a box of 4 x 4 x 2
    /// segments (66 points) two neighbours in one sector are welded in every sector: 62 points.
    #[test]
    fn a_weld_in_one_sector_is_made_in_every_sector() {
        let cage = Parameters { dimensions: [40.0; 3], segments: [2; 3], ..Default::default() }.build().unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (26, 24));
        let symmetry = quarter_turns(&cage);
        let (centre, east, west) = (at(&cage, 0.0, 0.0, 20.0), at(&cage, 20.0, 0.0, 20.0), at(&cage, -20.0, 0.0, 20.0));
        let (welded, _) = cage.weld_symmetric_with_map(&[centre, east], &symmetry).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (22, 20));
        let on_axis = at(&welded, 0.0, 0.0, 20.0);
        assert_eq!(symmetric(&welded, &symmetry).partners[on_axis], on_axis);
        assert_eq!(welded.points.iter().filter(|p| p.z == 20.0).count(), 5);
        let message = refusal(cage.weld_symmetric_with_map(&[east, west], &symmetry));
        assert!(message.contains("would be welded into several points in one place"), "{message}");

        let cage = Parameters { dimensions: [40.0; 3], segments: [4, 4, 2], ..Default::default() }.build().unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (66, 64));
        let symmetry = quarter_turns(&cage);
        let (welded, _) = cage.weld_symmetric_with_map(&[at(&cage, 10.0, 10.0, 20.0), at(&cage, 20.0, 10.0, 20.0)], &symmetry).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (62, 64));
        symmetric(&welded, &symmetry);
        for [x, y] in [[15.0, 10.0], [-10.0, 15.0], [-15.0, -10.0], [10.0, -15.0]] {
            assert!(welded.points.iter().any(|p| p.dist(Vec3::new(x, y, 20.0)) < 1e-9), "{x}, {y}");
        }
    }
}
