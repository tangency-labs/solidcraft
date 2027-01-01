//! Bridge and Weld on a cage with a symmetry. The copies of the picked points get the same edit, so
//! the cage has the symmetry afterwards too; where the picks and their copies meet, the edit is one
//! that is its own copy.
use super::symmetry::{PARTNER_TOLERANCE, Symmetry, canonical_cycle};
use super::topology_tools::{BridgeOptions, Sides, bridge_cells, bridge_rows, bridge_turn};
use super::{Cage, MAX_FACES, Result, bad, key};
use cad_geom::symmetry::SymmetryMap;
use cad_values::Vec3;
use solidcraft_geom::prelude::*;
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

/// After how many points of the first of two rings of `first` and `second` points the cells of
/// [`bridge_cells`] repeat. Turning the first ring by fewer lays the cells of three corners
/// elsewhere; rings of equal length have none, so there every turn of the first ring gives the
/// same faces as a turn of the second.
fn bridge_period(first: usize, second: usize) -> usize {
    let common = gcd(first, second).max(1);
    let (first, second) = (first / common, second / common);
    // The steps along both rings repeat after `first + second`, and a cell takes two of them.
    if (first + second) % 2 == 0 { first } else { 2 * first }
}

/// `symmetry` with partners for the points of a bridge's rings too. The bridge has `rings` rings
/// along `strands`, numbered from `first_new` on as [`bridge_rows`] numbers them. A ring point's
/// partner lies as far along the copy of its strand. Where that copy is a strand of the bridge,
/// or one that runs the other way, the partner is the bridge's own point there. Every other copy
/// is a strand of a copy of the bridge: its points are numbered after the bridge's, strand by
/// strand, and along each strand as on the one it is the copy of.
fn with_rings(symmetry: &Symmetry, strands: &[[usize; 2]], rings: usize, first_new: usize) -> Result<Symmetry> {
    let own = strands.len();
    let mut all = strands.to_vec();
    let mut places: BTreeMap<[usize; 2], usize> = all.iter().copied().zip(0..).collect();
    // For each strand the one its copy lies on, and whether that one runs the other way.
    let mut copies = Vec::new();
    while let Some(&[from, to]) = all.get(copies.len()) {
        let copy = [symmetry.image(from)?, symmetry.image(to)?];
        copies.push(match (places.get(&copy), places.get(&[copy[1], copy[0]])) {
            (Some(&place), _) => (place, false),
            (None, Some(&place)) => (place, true),
            (None, None) => {
                places.insert(copy, all.len());
                all.push(copy);
                (all.len() - 1, false)
            }
        });
    }
    let point = |strand: usize, ring: usize| first_new + if strand < own { ring * own + strand } else { rings * own + (strand - own) * rings + ring };
    let mut partners = symmetry.partners.clone();
    partners.resize(first_new + rings * all.len(), 0);
    for (strand, &(copy, turned)) in copies.iter().enumerate() {
        for ring in 0..rings {
            let partner = point(copy, if turned { rings - 1 - ring } else { ring });
            *partners.get_mut(point(strand, ring)).ok_or_else(|| bad("invalid symmetry partner"))? = partner;
        }
    }
    Ok(Symmetry { partners, ..symmetry.clone() })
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

    /// [`Cage::bridge_with`] on a cage with `symmetry`. Two boundaries whose copies are other
    /// boundaries are bridged as they are without symmetry, and every copy of the pair gets the
    /// copy of that bridge: its rings at the mirrored or turned places, its twist mirrored by a
    /// mirror. Two boundaries that are their own copies, or each other's, get the shortest bridge
    /// that is its own copy, turned by the twist where that keeps it its own copy: between a
    /// boundary and its mirror image that is the one from each point to its partner, and its
    /// middle ring lies in the mirror plane. Two boundaries on different sides of a
    /// mirror plane that are not each other's image are refused: the bridge and its mirror image
    /// would cross in the plane. Around an axis no such rule tells whether a bridge crosses its
    /// copies, so boundaries far apart around it are bridged as picked.
    pub fn bridge_symmetric(&self, vertices: [usize; 2], options: BridgeOptions, symmetry: &Symmetry) -> Result<Self> {
        symmetry.validate(self)?;
        let map = symmetry.map()?;
        let mirror = matches!(map, SymmetryMap::Mirror(_));
        let (a, mut b) = self.bridge_loops(vertices, options)?;
        let around = [copies(&a.iter().copied().collect(), symmetry)?, copies(&b.iter().copied().collect(), symmetry)?];
        let own = |copies: &[BTreeSet<usize>]| copies.iter().all(|copy| Some(copy) == copies.first());
        let swapped = symmetry.order() == 2 && around[0].get(1) == around[1].first();
        if swapped || (own(&around[0]) && own(&around[1])) {
            return self.bridge_own_copy(&a, &b, options, symmetry);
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
        self.bridge_paired(&a, &mut b, options.offset)?;
        let (strands, faces) = bridge_rows(&a, &b, Sides::Rings, options.segments, self.points.len())?;
        self.with_bridge_and_copies(&strands, &[], faces, options, symmetry)
    }

    /// The bridge between two runs of rim edges, `joined`, which has `strands` and `faces`
    /// ([`bridge_rows`]), on a cage with `symmetry`: with its copies, or alone where the two runs
    /// together are their own copy. Runs that meet their copies only in part are refused, and so is a
    /// bridge that would cross its mirror image.
    pub(super) fn bridge_runs_symmetric(
        &self,
        strands: &[[usize; 2]],
        joined: &[[usize; 2]],
        faces: Vec<Vec<usize>>,
        options: BridgeOptions,
        symmetry: &Symmetry,
    ) -> Result<Self> {
        symmetry.validate(self)?;
        let mut copy: BTreeSet<_> = joined.iter().map(|&[a, b]| key(a, b)).collect();
        let (picked, mut all) = (copy.len(), copy.clone());
        for _ in 1..symmetry.order() {
            copy = copy.iter().map(|&(a, b)| Ok(key(symmetry.image(a)?, symmetry.image(b)?))).collect::<Result<_>>()?;
            all.extend(&copy);
        }
        if all.len() == symmetry.order() * picked {
            let map = symmetry.map()?;
            let runs = || joined.iter().flatten().copied();
            if !one_side(self, runs(), &map)? {
                return Err(bad(
                    "this bridge would cross its mirror image in the mirror plane; select two runs on one side of it, or a run and its mirror image",
                ));
            }
            let bridged = self.with_bridge_and_copies(strands, joined, faces, options, symmetry)?;
            // The new points between the runs follow the faces at both and can swing over the plane.
            // The bridge's own come first, before those of its copies.
            let own = self.points.len()..self.points.len() + (options.segments - 1) * strands.len();
            if !one_side(&bridged, runs().chain(own), &map)? {
                return Err(bad(
                    "between its two ends this bridge would swing over the mirror plane and cross its mirror image; lower Blend, or use one segment",
                ));
            }
            return Ok(bridged);
        }
        if all.len() != picked {
            return Err(bad(
                "with symmetry on, these two runs meet their copies only in part; select the edges of one side only, or the whole of both runs",
            ));
        }
        let partners = with_rings(symmetry, strands, options.segments - 1, self.points.len())?;
        if !own_copies(&faces, &partners)? {
            return Err(bad(
                "with symmetry on, this bridge would not be its own copy; give both runs the same number of edges, or turn symmetry off to bridge them",
            ));
        }
        self.with_symmetric_bridge(strands, joined, faces, options, &partners)
    }

    /// This cage with the bridge of `strands` and `faces` ([`bridge_rows`]) and all its copies.
    fn with_bridge_and_copies(
        &self,
        strands: &[[usize; 2]],
        joined: &[[usize; 2]],
        mut faces: Vec<Vec<usize>>,
        options: BridgeOptions,
        symmetry: &Symmetry,
    ) -> Result<Self> {
        // Told before the copies are made: of many copies of a long bridge there would be a lot.
        if self.faces.len() + symmetry.order() * faces.len() > MAX_FACES {
            return Err(bad("the bridge and its copies exceed the editing budget"));
        }
        let partners = with_rings(symmetry, strands, options.segments - 1, self.points.len())?;
        let mut copy = faces.clone();
        for _ in 1..symmetry.order() {
            copy = images(&copy, &partners)?;
            faces.extend(copy.iter().cloned());
        }
        self.with_symmetric_bridge(strands, joined, faces, options, &partners)
    }

    /// The bridge between two boundaries that are their own copies, or each other's: the shortest
    /// one that is its own copy, by the summed length of its edges from `a` to `b`, turned by the
    /// offset. Where the boundaries differ in length `a` is turned as well, which lays the faces of
    /// three corners where their copies lie. An offset that leaves a bridge without the symmetry
    /// is refused with the ones that keep it.
    fn bridge_own_copy(&self, a: &[usize], b: &[usize], options: BridgeOptions, symmetry: &Symmetry) -> Result<Self> {
        let (first_new, rings) = (self.points.len(), options.segments - 1);
        // Where the edges from `a` to `b` start, counted along both.
        let cells: Vec<[usize; 2]> = bridge_cells(a.len(), b.len()).into_iter().map(|[start, _]| start).collect();
        let place = |boundary: &[usize], vertex: usize| boundary.iter().position(|&v| v == vertex);
        // The bridge with `a` turned by `start` and `b` by `shift`, when it is its own copy: its
        // strands, its faces and the partners of its ring points.
        let built = |start: usize, shift: usize| -> Result<Option<(Vec<[usize; 2]>, Vec<Vec<usize>>, Symmetry)>> {
            let (start, shift) = (start % a.len(), shift % b.len());
            // The copy of its first edge from `a` to `b` has to be one of its edges. That is
            // quick to tell, and leaves few pairings to build.
            let copy = [symmetry.image(a[start])?, symmetry.image(b[shift])?];
            let ends = place(a, copy[0]).zip(place(b, copy[1])).or_else(|| place(a, copy[1]).zip(place(b, copy[0])));
            if !ends.is_some_and(|(i, j)| cells.contains(&[(i + a.len() - start) % a.len(), (j + b.len() - shift) % b.len()])) {
                return Ok(None);
            }
            let (mut first, mut second) = (a.to_vec(), b.to_vec());
            first.rotate_left(start);
            second.rotate_left(shift);
            let (_, row) = bridge_rows(&first, &second, Sides::Rings, 1, first_new)?;
            if !own_copies(&row, symmetry)? {
                return Ok(None);
            }
            if rings == 0 {
                return Ok(Some((Vec::new(), row, symmetry.clone())));
            }
            let (strands, faces) = bridge_rows(&first, &second, Sides::Rings, options.segments, first_new)?;
            let partners = with_rings(symmetry, &strands, rings, first_new)?;
            // A copy of a strand that is no strand of the bridge would have brought points of its own.
            let own = partners.partners.len() == first_new + rings * strands.len() && own_copies(&faces, &partners)?;
            Ok(own.then_some((strands, faces, partners)))
        };
        let mut pairings = Vec::new();
        for start in 0..bridge_period(a.len(), b.len()) {
            for shift in 0..b.len() {
                let mut length = 0.0;
                for &[i, j] in &cells {
                    length += self.point(a[(i + start) % a.len()])?.dist(self.point(b[(j + shift) % b.len()])?);
                }
                pairings.push((length, start, shift));
            }
        }
        // Of equally short ones the least turn, as without symmetry.
        pairings.sort_by(|(x, ..), (y, ..)| x.total_cmp(y));
        let mut nearest = None;
        for &(_, start, shift) in &pairings {
            if let Some(bridge) = built(start, shift)? {
                nearest = Some((start, shift, bridge));
                break;
            }
        }
        let Some((start, nearest, bridge)) = nearest else {
            return Err(bad("no bridge between these two boundaries has the Form's symmetry; turn symmetry off to bridge them"));
        };
        let turn = bridge_turn(b.len(), options.offset)?;
        let Some((strands, faces, partners)) = (if turn == 0 { Some(bridge) } else { built(start, nearest + turn)? }) else {
            let mut twists = Vec::new();
            for twist in 0..b.len() {
                if built(start, nearest + twist)?.is_some() {
                    twists.push(twist.to_string());
                }
            }
            return Err(bad(&format!(
                "with symmetry on, a twist of {} leaves no bridge between these two boundaries that has the Form's symmetry; of the twists up to a \
                 whole turn of {} points these keep it: {}",
                options.offset,
                b.len(),
                twists.join(", ")
            )));
        };
        self.with_symmetric_bridge(&strands, &[], faces, options, &partners)
    }

    /// This cage with the `faces` of a bridge and of its copies, whose rings lie along `strands`
    /// and their copies; `partners` has the partners of the ring points ([`with_rings`]). The
    /// kernel places the rings along `strands`. Each ring point and its copies then lie exactly
    /// where the symmetry puts the first of them, and one that is its own copy on the plane or
    /// the axis.
    fn with_symmetric_bridge(
        &self,
        strands: &[[usize; 2]],
        joined: &[[usize; 2]],
        faces: Vec<Vec<usize>>,
        options: BridgeOptions,
        partners: &Symmetry,
    ) -> Result<Self> {
        let map = partners.map()?;
        let first_new = self.points.len();
        let missing = || bad("invalid symmetry partner");
        let mut points = self.bridge_rings(strands, joined, options)?;
        points.resize(partners.partners.len().checked_sub(first_new).ok_or_else(missing)?, Vec3::ZERO);
        for id in first_new..partners.partners.len() {
            let orbit = partners.orbit(id)?;
            // Placed with the first of them, which is one of the bridge's own points.
            if orbit.iter().any(|&copy| copy < id) {
                continue;
            }
            let first = *points.get(id - first_new).ok_or_else(missing)?;
            let first = if orbit.len() == 1 { map.project(first) } else { first };
            for (steps, &copy) in orbit.iter().enumerate() {
                *copy.checked_sub(first_new).and_then(|new| points.get_mut(new)).ok_or_else(missing)? = map.point(first, steps);
            }
        }
        let rings = !points.is_empty();
        let bridged = self.with_bridge(points, faces)?;
        // The partners are found again by position, which two points in one place do not allow.
        if rings && !partners.rederive(&bridged).is_ok_and(|found| found.partners == partners.partners) {
            return Err(bad("with symmetry on, a new point of the bridge cannot lie where another point of the Form lies; change Segments, Twist \
                            or Blend"));
        }
        Ok(bridged)
    }
}

#[cfg(test)]
mod tests {
    use super::super::primitives::Parameters;
    use super::*;
    use cad_geom::symmetry::{CircularAxis, MirrorPlane};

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
            let bridged = cage.bridge_symmetric(picks, BridgeOptions::default(), &symmetry).unwrap();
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
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry).unwrap();
        assert_eq!(bridged.faces[4..8], [vec![1, 0, 4, 7], vec![2, 1, 7, 6], vec![3, 2, 6, 5], vec![0, 3, 5, 4]]);
        assert_eq!(bridged.faces[8..], [vec![12, 15, 11, 10], vec![13, 12, 10, 9], vec![14, 13, 9, 8], vec![15, 14, 8, 11]]);
        // Top right to bottom left, and bottom right to top left: across the plane, not to the image.
        assert_eq!(cage.bridge([0, 12]).unwrap().faces.len(), 8);
        for picks in [[0, 12], [4, 8]] {
            let message = refusal(cage.bridge_symmetric(picks, BridgeOptions::default(), &symmetry));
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
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry).unwrap();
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
            let bridged = cage.bridge_symmetric(picks, BridgeOptions::default(), &symmetry).unwrap();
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
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry).unwrap();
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
            refusal(turned.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry))
                .contains("no bridge between these two boundaries has the Form's symmetry")
        );

        let mixed = plates(&[top(0.0, 0.0, 4.0), bottom(10.0, 0.0, 4.0), mirrored(bottom(10.0, 0.0, 4.0))]);
        let symmetry = mirror_x(&mixed);
        assert!(
            refusal(mixed.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry))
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
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (32, 24));
        assert!(bridged.boundary_loops().unwrap().is_empty());
        assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
        for (sector, faces) in bridged.faces[8..].chunks(4).enumerate() {
            let own = [[1, 0, 4, 7], [2, 1, 7, 6], [3, 2, 6, 5], [0, 3, 5, 4]].map(|face| face.map(|v| v + 8 * sector).to_vec());
            assert_eq!(faces, own);
        }

        let around = plates(&[top(0.0, 0.0, 10.0), bottom(0.0, 0.0, 10.0)]);
        let symmetry = quarter_turns(&around);
        let bridged = around.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry).unwrap();
        assert_eq!(bridged, around.bridge([0, 4]).unwrap());
        symmetric(&bridged, &symmetry);

        let mut mixed = vec![top(0.0, 0.0, 2.0), bottom(10.0, 10.0, 2.0)];
        for _ in 1..4 {
            mixed.push(turned(mixed[mixed.len() - 1]));
        }
        let mixed = plates(&mixed);
        let symmetry = quarter_turns(&mixed);
        assert!(
            refusal(mixed.bridge_symmetric([0, 4], BridgeOptions::default(), &symmetry))
                .contains("with circular symmetry, Bridge takes two boundaries of one sector")
        );
    }

    fn faces_of(faces: &[[usize; 4]]) -> Vec<Vec<usize>> {
        faces.iter().map(|face| face.to_vec()).collect()
    }
    fn cycles(cage: &Cage) -> BTreeSet<Vec<usize>> {
        cage.faces.iter().cloned().map(|face| canonical_cycle(face).unwrap()).collect()
    }
    /// Two open tubes on the Z axis: one from z = -10 up to its opening at z = 0 with the outline
    /// `low`, one from its opening at z = `gap` up to z = `gap` + 10 with the outline `high`. Both
    /// outlines run counter-clockwise seen from above. Points, each row in outline order: the far
    /// end of the lower tube, its opening, the upper tube's opening, its far end.
    fn tubes(low: &[[f64; 2]], high: &[[f64; 2]], gap: f64) -> Cage {
        let mut cage = Cage::default();
        for (outline, levels) in [(low, [-10.0, 0.0]), (high, [gap, gap + 10.0])] {
            let (first, n) = (cage.points.len(), outline.len());
            for z in levels {
                cage.points.extend(outline.iter().map(|&[x, y]| Vec3::new(x, y, z)));
            }
            cage.faces.extend((0..n).map(|i| vec![first + i, first + (i + 1) % n, first + n + (i + 1) % n, first + n + i]));
        }
        cage.validate().unwrap();
        cage
    }

    /// The four plates of the first test: 0 to 3 above 4 to 7 right of the mirror plane, joined 0
    /// with 4, 1 with 7, 2 with 6 and 3 with 5. Two rows of faces at blend 0 put a ring midway on
    /// those straight lines, at z = 0: the points 16 to 19 below 0 to 3. The left bridge is the
    /// mirror image: its ring is 20 to 23 at the mirrored places, and its faces are the right
    /// ones on the partners, turned over ([1, 0, 16, 17] gives [10, 11, 20, 21] and, turned over,
    /// [21, 20, 11, 10]).
    ///
    /// Three rows put two rings on the lines, at z = 10/3 and z = -10/3. The right ones are
    /// numbered ring by ring, 16 to 19 and 20 to 23. The left ones follow strand by strand: 24 and
    /// 25 on the image of the line below 0, 26 and 27 on that of the line below 1, and so on. Two
    /// bridges of three rows of four faces: 4 + 24 faces on 16 + 16 points.
    ///
    /// A twist of 1 joins 0 with 7, 1 with 6, 2 with 5 and 3 with 4, so the right ring lies in the
    /// middles of the sides of the square: below (10, -5), (15, 0), (10, 5) and (5, 0). The left
    /// bridge is still the mirror image, so it is twisted the other way round. Picked on the left
    /// (8 is the image of 3, 13 of 6), a twist of 1 joins 8 with 13 and so 3 with 6 on the right,
    /// which is what a twist of -1 picked on the right does.
    #[test]
    fn a_bridge_of_two_rows_beside_the_mirror_plane_gets_its_ring_mirrored() {
        let cage = plates(&[top(10.0, 0.0, 5.0), bottom(10.0, 0.0, 5.0), mirrored(top(10.0, 0.0, 5.0)), mirrored(bottom(10.0, 0.0, 5.0))]);
        let symmetry = mirror_x(&cage);
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 2, offset: 0, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (24, 20));
        assert_eq!(bridged.points[..16], cage.points[..]);
        assert!(bridged.boundary_loops().unwrap().is_empty());
        for (place, [x, y]) in [[5.0, -5.0], [15.0, -5.0], [15.0, 5.0], [5.0, 5.0]].into_iter().enumerate() {
            assert!(bridged.points[16 + place].dist(Vec3::new(x, y, 0.0)) < 1e-12, "{place}");
            let Vec3 { x, y, z } = bridged.points[16 + place];
            assert_eq!(bridged.points[20 + place], Vec3::new(-x, y, z), "{place}");
        }
        assert_eq!(symmetric(&bridged, &symmetry).partners[16..], [20, 21, 22, 23, 16, 17, 18, 19]);
        let right =
            [[[1, 0, 16, 17], [2, 1, 17, 18], [3, 2, 18, 19], [0, 3, 19, 16]], [[17, 16, 4, 7], [18, 17, 7, 6], [19, 18, 6, 5], [16, 19, 5, 4]]];
        let left = [
            [[21, 20, 11, 10], [22, 21, 10, 9], [23, 22, 9, 8], [20, 23, 8, 11]],
            [[12, 15, 20, 21], [13, 12, 21, 22], [14, 13, 22, 23], [15, 14, 23, 20]],
        ];
        assert_eq!(bridged.faces[4..12], faces_of(&right.concat()));
        assert_eq!(bridged.faces[12..], faces_of(&left.concat()));
        // Without symmetry the same picks and fields bridge the right pair only, with the same ring.
        let plain = cage.bridge_with([0, 4], BridgeOptions { segments: 2, offset: 0, blend: 0.0 }).unwrap();
        assert_eq!((plain.points.len(), &plain.faces[4..]), (20, &bridged.faces[4..12]));

        let thirds = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 3, offset: 0, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!((thirds.points.len(), thirds.faces.len()), (32, 28));
        assert!(thirds.boundary_loops().unwrap().is_empty());
        for (place, [x, y]) in [[5.0, -5.0], [15.0, -5.0], [15.0, 5.0], [5.0, 5.0]].into_iter().enumerate() {
            for (ring, z) in [10.0 / 3.0, -10.0 / 3.0].into_iter().enumerate() {
                let own = thirds.points[16 + 4 * ring + place];
                assert!(own.dist(Vec3::new(x, y, z)) < 1e-9, "{place}, {ring}");
                assert_eq!(thirds.points[24 + 2 * place + ring], Vec3::new(-own.x, own.y, own.z), "{place}, {ring}");
            }
        }
        assert_eq!(symmetric(&thirds, &symmetry).partners[16..], [24, 26, 28, 30, 25, 27, 29, 31, 16, 20, 17, 21, 18, 22, 19, 23]);

        let twisted = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 2, offset: 1, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!((twisted.points.len(), twisted.faces.len()), (24, 20));
        for (place, [x, y]) in [[10.0, -5.0], [15.0, 0.0], [10.0, 5.0], [5.0, 0.0]].into_iter().enumerate() {
            assert!(twisted.points[16 + place].dist(Vec3::new(x, y, 0.0)) < 1e-12, "{place}");
            assert!(twisted.points[20 + place].dist(Vec3::new(-x, y, 0.0)) < 1e-12, "{place}");
        }
        assert_eq!(twisted.faces[8..12], faces_of(&[[17, 16, 7, 6], [18, 17, 6, 5], [19, 18, 5, 4], [16, 19, 4, 7]]));
        assert_eq!(symmetric(&twisted, &symmetry).partners[16..], [20, 21, 22, 23, 16, 17, 18, 19]);
        let one_row = |picks, offset| cage.bridge_symmetric(picks, BridgeOptions { offset, ..Default::default() }, &symmetry).unwrap();
        assert_eq!(cycles(&one_row([9, 14], 1)), cycles(&one_row([0, 4], -1)));
        assert_ne!(cycles(&one_row([9, 14], 1)), cycles(&one_row([0, 4], 1)));
        let edges: BTreeSet<_> = one_row([9, 14], 1).edges().unwrap().into_iter().collect();
        assert!(edges.contains(&[8, 13]) && edges.contains(&[3, 6]));
    }

    /// The plate above and the plate below across the mirror plane, 20 mm apart, joined 0 with 4,
    /// 1 with 7, 2 with 6 and 3 with 5. Three rows of faces at blend 0 put two rings on those
    /// straight lines, a third and two thirds of the way down: 8 to 11 at z = 10/3 and 12 to 15 at
    /// z = -10/3, below 0 to 3. That is the bridge without symmetry, and it is its own image: 8
    /// with 9 and 10 with 11 as 0 with 1 and 2 with 3.
    ///
    /// A twist of 1 joins 0 with 7 and 1 with 6; the image of the first pair is 1 with 4, which is
    /// no pair, so it is refused. A twist of 2 joins 0 with 6 and 1 with 5, each the other's
    /// image, and 2 with 4 and 3 with 7: of the four twists 0 and 2 keep the symmetry. With two
    /// rows that twist puts all four ring points into the middle of the cube, where the four
    /// diagonals cross: refused. With three rows the rings lie a third and two thirds along the
    /// diagonals, at (-10/3, -10/3, 10/3) and (10/3, 10/3, -10/3) on the one from point 0.
    #[test]
    fn a_bridge_of_several_rows_between_boundaries_across_the_mirror_plane_is_its_own_image() {
        let cage = plates(&[top(0.0, 0.0, 10.0), bottom(0.0, 0.0, 10.0)]);
        let symmetry = mirror_x(&cage);
        let options = BridgeOptions { segments: 3, offset: 0, blend: 0.0 };
        let bridged = cage.bridge_symmetric([0, 4], options, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (16, 14));
        let third = 10.0 / 3.0;
        for (ring, z) in [(8, third), (12, -third)] {
            for (place, [x, y]) in [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]].into_iter().enumerate() {
                assert!(bridged.points[ring + place].dist(Vec3::new(x, y, z)) < 1e-12, "{ring} {place}");
            }
        }
        let Vec3 { x, y, z } = bridged.points[8];
        assert_eq!(bridged.points[9], Vec3::new(-x, y, z));
        assert_eq!(symmetric(&bridged, &symmetry).partners, [1, 0, 3, 2, 7, 6, 5, 4, 9, 8, 11, 10, 13, 12, 15, 14]);
        let rows = [
            [[1, 0, 8, 9], [2, 1, 9, 10], [3, 2, 10, 11], [0, 3, 11, 8]],
            [[9, 8, 12, 13], [10, 9, 13, 14], [11, 10, 14, 15], [8, 11, 15, 12]],
            [[13, 12, 4, 7], [14, 13, 7, 6], [15, 14, 6, 5], [12, 15, 5, 4]],
        ];
        assert_eq!(bridged.faces[2..], faces_of(&rows.concat()));
        assert_eq!(bridged.faces, cage.bridge_with([0, 4], options).unwrap().faces);

        let twist = |segments, offset| cage.bridge_symmetric([0, 4], BridgeOptions { segments, offset, blend: 0.0 }, &symmetry);
        for offset in [1, -1, 3, 5] {
            let message = refusal(twist(1, offset));
            let expected = format!(
                "with symmetry on, a twist of {offset} leaves no bridge between these two boundaries that has the Form's symmetry; of the twists up \
                 to a whole turn of 4 points these keep it: 0, 2"
            );
            assert_eq!(message, expected);
        }
        let half = twist(1, 2).unwrap();
        assert_eq!(half.faces[2..], faces_of(&[[1, 0, 6, 5], [2, 1, 5, 4], [3, 2, 4, 7], [0, 3, 7, 6]]));
        assert_eq!(half, cage.bridge_with([0, 4], BridgeOptions { offset: 2, ..Default::default() }).unwrap());
        assert_eq!(twist(1, -2).unwrap(), half);
        symmetric(&half, &symmetry);
        let message = refusal(twist(2, 2));
        assert!(message.contains("a new point of the bridge cannot lie where another point of the Form lies"), "{message}");
        let thirds = twist(3, 2).unwrap();
        assert_eq!((thirds.points.len(), thirds.faces.len()), (16, 14));
        assert!(thirds.points[8].dist(Vec3::new(-third, -third, third)) < 1e-12 && thirds.points[12].dist(Vec3::new(third, third, -third)) < 1e-12);
        assert_eq!(symmetric(&thirds, &symmetry).partners[8..], [9, 8, 11, 10, 13, 12, 15, 14]);
    }

    /// The steps along both rings repeat after the two counts in lowest terms, and a cell takes
    /// two steps. 6 and 10 points are 3 and 5: eight steps are four whole cells, so the cells
    /// repeat after 3 points of the first ring, and after 5 where the ring of 10 is the first. 4
    /// and 6 are 2 and 3: five steps are no whole number of cells, so the cells repeat only after
    /// ten steps, a whole turn of the 4 points. 3 and 5 share no divisor: a whole turn. Equal
    /// rings have one cell for each point.
    #[test]
    fn the_cells_of_a_bridge_repeat_after_its_period() {
        assert_eq!([(6, 10), (10, 6), (4, 6), (3, 5), (5, 5)].map(|(a, b)| bridge_period(a, b)), [3, 5, 4, 3, 1]);
    }

    /// The plate at x = 10 and its image at x = -10, joined point to partner: 0 with 7, 1 with 6,
    /// 2 with 5 and 3 with 4. Each of those lines is its own image, turned round. Two rows of
    /// faces put the one ring into the mirror plane, every point its own partner. At blend 1 each
    /// line leaves a corner of the plate along the plate's diagonal there and arrives the same
    /// way, both tangents as long as the 20 mm between the plates: its middle lies a quarter of
    /// that, 5 mm, out along the diagonal, which is 5 / sqrt(2) in y and in z. Three rows at
    /// blend 0 put a ring at x = 10/3 and one at x = -10/3, each the other's image.
    #[test]
    fn a_bridge_of_several_rows_across_the_mirror_plane_has_its_middle_ring_in_the_plane() {
        let right = [[10.0, -5.0, -5.0], [10.0, 5.0, -5.0], [10.0, 5.0, 5.0], [10.0, -5.0, 5.0]];
        let cage = plates(&[right, mirrored(right)]);
        let symmetry = mirror_x(&cage);
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 2, ..Default::default() }, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (12, 10));
        assert!(bridged.boundary_loops().unwrap().is_empty());
        let out = 5.0 + 5.0 / 2.0_f64.sqrt();
        for (place, [y, z]) in [[-out, -out], [out, -out], [out, out], [-out, out]].into_iter().enumerate() {
            assert_eq!(bridged.points[8 + place].x, 0.0, "{place}");
            assert!(bridged.points[8 + place].dist(Vec3::new(0.0, y, z)) < 1e-12, "{place} {:?}", bridged.points[8 + place]);
        }
        assert_eq!(symmetric(&bridged, &symmetry).partners, [7, 6, 5, 4, 3, 2, 1, 0, 8, 9, 10, 11]);
        let rows = [[[1, 0, 8, 9], [2, 1, 9, 10], [3, 2, 10, 11], [0, 3, 11, 8]], [[9, 8, 7, 6], [10, 9, 6, 5], [11, 10, 5, 4], [8, 11, 4, 7]]];
        assert_eq!(bridged.faces[2..], faces_of(&rows.concat()));

        let thirds = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 3, offset: 0, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!((thirds.points.len(), thirds.faces.len()), (16, 14));
        for (place, [_, y, z]) in right.into_iter().enumerate() {
            assert!(thirds.points[8 + place].dist(Vec3::new(10.0 / 3.0, y, z)) < 1e-12, "{place}");
            let Vec3 { x, y, z } = thirds.points[8 + place];
            assert_eq!(thirds.points[12 + place], Vec3::new(-x, y, z), "{place}");
        }
        assert_eq!(symmetric(&thirds, &symmetry).partners[8..], [12, 13, 14, 15, 8, 9, 10, 11]);

        // A left plate 0.1 micrometres off its place is still the image: partners are found to 2
        // micrometres. Midway between the plates is then 0.05 micrometres beside the plane, and a
        // ring point that is its own partner is put into the plane.
        let mut left = mirrored(right);
        left.iter_mut().for_each(|point| point[0] += 1e-7);
        let cage = plates(&[right, left]);
        let symmetry = mirror_x(&cage);
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 2, offset: 0, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!(bridged.points[8..].iter().map(|p| p.x).collect::<Vec<_>>(), [0.0; 4]);
    }

    /// A tube with four points below one with six, mirrored about YZ. Below, at z = 0: 4 right
    /// (10, 0), 5 behind (0, 10), 6 left, 7 in front (0, -10). Above, at z = 6: 8 (8, 6),
    /// 9 (0, 10), 10 (-8, 6), 11 (-8, -2), 12 (0, -6), 13 (8, -2). 5, 7, 9 and 12 lie in the
    /// mirror plane. Five faces join them, one of which has three corners above: [p, a, b, c] at a
    /// point p below. It has to be its own image, so p and b lie in the plane.
    ///
    /// Without symmetry that face comes at the third point of the lower opening, which runs 4, 7,
    /// 6, 5: at 6, beside the plane. With symmetry the lower opening is turned as well. Of the
    /// bridges that are their own image the one with p = 5 and b = 9 is the shortest: its edges
    /// between the openings are 7-12 (sqrt 52), 6-11 and 4-13 (sqrt 44 each), 5-10 and 5-8
    /// (sqrt 116 each), 42.02 mm in all; with p = 7 and b = 12 they are 5-9 (6), 4-8 and 6-10
    /// (sqrt 76 each), 7-13 and 7-11 (sqrt 164 each), 49.05 mm; the two with p and b on
    /// opposite sides are over 90 mm. So the faces are [6, 7, 12, 11], [5, 6, 11, 10],
    /// [5, 10, 9, 8], [4, 5, 8, 13] and [7, 4, 13, 12].
    ///
    /// Two rows at blend 0 put a ring of four points midway between 7 and 12, 6 and 11, 5 and 9,
    /// 4 and 13: the points 20 to 23 at (0, -8, 3), (-9, -1, 3), (0, 10, 3) and (9, -1, 3). The
    /// face with three corners above lies in the upper row. A twist turns the upper opening only:
    /// b is 9 or 12 at a twist of 0 or 3.
    #[test]
    fn a_bridge_between_unequal_boundaries_across_the_mirror_plane_turns_both_to_be_its_own_image() {
        let low = [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]];
        let high = [[8.0, 6.0], [0.0, 10.0], [-8.0, 6.0], [-8.0, -2.0], [0.0, -6.0], [8.0, -2.0]];
        let cage = tubes(&low, &high, 6.0);
        assert_eq!((cage.points.len(), cage.faces.len()), (20, 10));
        assert_eq!(cage.boundary_loops().unwrap()[1..3], [vec![4, 7, 6, 5], vec![8, 9, 10, 11, 12, 13]]);
        let symmetry = mirror_x(&cage);
        assert_eq!(symmetry.partners[4..14], [6, 5, 4, 7, 10, 9, 8, 13, 12, 11]);
        // Without symmetry: the face with three corners above is at 6, and none is at its image 4.
        let plain = cage.bridge([4, 8]).unwrap();
        let above = |face: &&Vec<usize>| face.iter().filter(|&&v| (8..14).contains(&v)).count() == 3;
        assert_eq!(plain.faces[10..].iter().filter(above).map(|face| face[0]).collect::<Vec<_>>(), [6]);
        assert!(symmetry.validate_reflection(&plain).is_err());

        let bridged = cage.bridge_symmetric([4, 8], BridgeOptions::default(), &symmetry).unwrap();
        assert_eq!(bridged.points, cage.points);
        assert_eq!(bridged.faces[10..], faces_of(&[[6, 7, 12, 11], [5, 6, 11, 10], [5, 10, 9, 8], [4, 5, 8, 13], [7, 4, 13, 12]]));
        assert_eq!(symmetric(&bridged, &symmetry).partners, symmetry.partners);
        // Either opening first, by any of its points: the same faces.
        assert_eq!(cycles(&cage.bridge_symmetric([12, 6], BridgeOptions::default(), &symmetry).unwrap()), cycles(&bridged));

        let options = BridgeOptions { segments: 2, offset: 0, blend: 0.0 };
        let two = cage.bridge_symmetric([4, 8], options, &symmetry).unwrap();
        assert_eq!((two.points.len(), two.faces.len()), (24, 19));
        for (place, [x, y]) in [[0.0, -8.0], [-9.0, -1.0], [0.0, 10.0], [9.0, -1.0]].into_iter().enumerate() {
            assert!(two.points[20 + place].dist(Vec3::new(x, y, 3.0)) < 1e-12, "{place}");
        }
        assert_eq!((two.points[20].x, two.points[22].x), (0.0, 0.0));
        let Vec3 { x, y, z } = two.points[21];
        assert_eq!(two.points[23], Vec3::new(-x, y, z));
        assert_eq!(symmetric(&two, &symmetry).partners[20..], [20, 23, 22, 21]);
        let rows = [
            vec![[6, 7, 20, 21], [5, 6, 21, 22], [4, 5, 22, 23], [7, 4, 23, 20]],
            vec![[21, 20, 12, 11], [22, 21, 11, 10], [22, 10, 9, 8], [23, 22, 8, 13], [20, 23, 13, 12]],
        ];
        assert_eq!(two.faces[10..], faces_of(&rows.concat()));

        let twist = |offset| cage.bridge_symmetric([4, 8], BridgeOptions { offset, ..Default::default() }, &symmetry);
        for offset in [1, 2, 4, 5] {
            let message = refusal(twist(offset));
            assert!(message.contains(&format!("a twist of {offset} leaves no bridge")), "{message}");
            assert!(message.ends_with("of the twists up to a whole turn of 6 points these keep it: 0, 3"), "{message}");
        }
        let half = twist(3).unwrap();
        assert_eq!(half.faces[10..], faces_of(&[[6, 7, 9, 8], [5, 6, 8, 13], [5, 13, 12, 11], [4, 5, 11, 10], [7, 4, 10, 9]]));
        symmetric(&half, &symmetry);
    }

    /// Four sectors about Z with a plate above and one below in each, as two tests above. Two
    /// rows of faces at blend 0 put a ring at z = 0 below the points 0 to 3 of the first sector:
    /// 32 to 35. Every further sector gets the ring a quarter turn on, (x, y) at (-y, x): 36 to 39,
    /// 40 to 43 and 44 to 47, and the first sector's eight faces on its own points, the cage's
    /// 8 further and the ring's 4 further per sector.
    ///
    /// Between two plates around the axis every twist keeps the symmetry: a turn about the axis
    /// carries every pair of a twisted bridge onto the next pair.
    #[test]
    fn a_bridge_of_two_rows_in_one_sector_gets_its_ring_in_every_sector() {
        let mut sectors = vec![top(10.0, 10.0, 5.0), bottom(10.0, 10.0, 5.0)];
        for _ in 1..4 {
            sectors.extend([turned(sectors[sectors.len() - 2]), turned(sectors[sectors.len() - 1])]);
        }
        let cage = plates(&sectors);
        let symmetry = quarter_turns(&cage);
        let bridged = cage.bridge_symmetric([0, 4], BridgeOptions { segments: 2, offset: 0, blend: 0.0 }, &symmetry).unwrap();
        assert_eq!((bridged.points.len(), bridged.faces.len()), (48, 40));
        assert!(bridged.boundary_loops().unwrap().is_empty());
        for (place, [mut x, mut y]) in [[5.0, 5.0], [15.0, 5.0], [15.0, 15.0], [5.0, 15.0]].into_iter().enumerate() {
            for sector in 0..4 {
                assert!(bridged.points[32 + 4 * sector + place].dist(Vec3::new(x, y, 0.0)) < 1e-9, "{sector} {place}");
                (x, y) = (-y, x);
            }
        }
        let found = symmetric(&bridged, &symmetry);
        assert_eq!(found.partners[32..], (0..16).map(|v| 32 + (v + 4) % 16).collect::<Vec<_>>());
        let own = [[1, 0, 32, 33], [2, 1, 33, 34], [3, 2, 34, 35], [0, 3, 35, 32], [33, 32, 4, 7], [34, 33, 7, 6], [35, 34, 6, 5], [32, 35, 5, 4]];
        for (sector, faces) in bridged.faces[8..].chunks(8).enumerate() {
            let further = |v: usize| if v < 32 { v + 8 * sector } else { v + 4 * sector };
            assert_eq!(faces, faces_of(&own.map(|face| face.map(further))));
        }

        let around = plates(&[top(0.0, 0.0, 10.0), bottom(0.0, 0.0, 10.0)]);
        let symmetry = quarter_turns(&around);
        // A quarter turn carries (-10, -10) to (10, -10): 0 to 1 above, 4 to 7 below.
        assert_eq!(symmetry.partners, [1, 2, 3, 0, 7, 4, 5, 6]);
        for offset in 0..4 {
            let options = BridgeOptions { segments: 3, offset, blend: 0.0 };
            let twisted = around.bridge_symmetric([0, 4], options, &symmetry).unwrap();
            assert_eq!(twisted.faces, around.bridge_with([0, 4], options).unwrap().faces);
            assert_eq!(symmetric(&twisted, &symmetry).partners[8..], [9, 10, 11, 8, 13, 14, 15, 12], "{offset}");
        }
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
