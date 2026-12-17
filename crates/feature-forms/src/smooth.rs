//! Smooth and Even out for Form points: which points may move, and in which level of a refined
//! Form each finds its neighbours. The steps are the kernel's.
use super::hierarchy::{Hierarchy, edge_uses};
use super::{Cage, EdgeCrease, Result, bad};
use cad_values::Vec3;
use solidcraft_kernel::form_services::form_cage::{self, SmoothLevel};
use solidcraft_kernel::form_services::form_subdivision::decay_sharpness;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub use solidcraft_kernel::form_services::form_cage::Smoothing;

fn creased(creases: &[EdgeCrease]) -> Vec<[usize; 2]> {
    creases.iter().filter(|crease| crease.sharpness > 0.0).map(|crease| crease.edge).collect()
}

/// How many creased edges end at each point, of the creases that are still there after `finer`
/// more levels: a crease loses sharpness with every level.
fn crease_ends(creases: &[EdgeCrease], finer: usize) -> BTreeMap<usize, usize> {
    let mut ends = BTreeMap::new();
    for crease in creases.iter().filter(|crease| (0..finer).fold(crease.sharpness, |sharpness, _| decay_sharpness(sharpness)) > 0.0) {
        for id in crease.edge {
            *ends.entry(id).or_insert(0) += 1;
        }
    }
    ends
}

/// The points on an edge that only one face has.
fn rim(faces: &[Vec<usize>]) -> BTreeSet<usize> {
    edge_uses(faces).into_iter().filter(|(_, faces)| faces.len() == 1).flat_map(|((a, b), _)| [a, b]).collect()
}

/// Step the `moving` points (each with a weight from 0 to 1) `iterations` times toward the
/// average of their neighbours along the cage edges. `points` holds a position for every point
/// of `cage`, control or surface points alike. Returns the points that moved, each with where it
/// ends.
///
/// A point with a vertex crease stays. On a refined Form (`cage` is its evaluator) a point finds
/// its neighbours in the level it is edited at, the hidden points of that level included, so
/// faces of other depths beside it do not pull it. It stays where that level does not show what
/// the Form shows: a rim or a crease that only one of the two has, a collapsed side. The rim of
/// a capped opening is a rim: the cap follows it.
pub fn smooth_points(
    cage: &Cage,
    hierarchy: Option<&Hierarchy>,
    points: &[Vec3],
    moving: &[(usize, f64)],
    mode: Smoothing,
    strength: f64,
    iterations: usize,
) -> Result<Vec<(usize, Vec3)>> {
    let sharp = |cage: &Cage| cage.vertex_creases.iter().filter(|crease| crease.sharpness > 0.0).map(|crease| crease.vertex).collect::<BTreeSet<_>>();
    let pinned = sharp(cage);
    // Faces, creased edges and moving points of each level.
    let mut levels = Vec::new();
    if let Some(hierarchy) = hierarchy {
        let layout = hierarchy.layout()?;
        let collapsed: Vec<_> = layout.collapse.iter().flat_map(|site| site.boundary).collect();
        // A cap follows the rim of its opening, which stays a rim: the cap is no face here.
        let mut skin = layout.faces;
        for cap in hierarchy.quad_cap_faces() {
            if let Some(face) = skin.get_mut(cap) {
                face.clear();
            }
        }
        let shown = (rim(&skin), crease_ends(&cage.edge_creases, 0));
        for level in 0..=hierarchy.depth {
            let wanted: Vec<_> = moving.iter().copied().filter(|(id, _)| hierarchy.controls.get(id) == Some(&level)).collect();
            if wanted.is_empty() {
                continue;
            }
            let faces = hierarchy.level_faces(level)?;
            let coarser = if level < hierarchy.depth { Some(hierarchy.evaluate_at_depth(level)?) } else { None };
            let own = coarser.as_ref().unwrap_or(cage);
            // A sharp point of the level or of the Form stays. A crease of the level counts as
            // shown though it has faded on the way to the Form's evaluator.
            let here = (rim(&faces), crease_ends(&own.edge_creases, hierarchy.depth - level));
            let pinned_here = sharp(own);
            let stays = |id: usize| {
                pinned.contains(&id)
                    || pinned_here.contains(&id)
                    || collapsed.contains(&id)
                    || here.0.contains(&id) != shown.0.contains(&id)
                    || here.1.get(&id) != shown.1.get(&id)
            };
            let free: Vec<_> = wanted.into_iter().filter(|&(id, _)| !stays(id)).collect();
            levels.push((Cow::Owned(faces), creased(&own.edge_creases), free));
        }
    } else {
        let free: Vec<_> = moving.iter().copied().filter(|(id, _)| !pinned.contains(id)).collect();
        levels.push((Cow::Borrowed(cage.faces.as_slice()), creased(&cage.edge_creases), free));
    }
    let levels: Vec<_> = levels.iter().map(|(faces, creased_edges, moving)| SmoothLevel { faces, creased_edges, moving }).collect();
    form_cage::smooth_points(points, &levels, mode, strength, iterations).map_err(|error| bad(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive;
    use solidcraft_geom::prelude::*;

    /// The point of `cage` above (x, y).
    fn at(cage: &Cage, x: f64, y: f64) -> usize {
        cage.points.iter().position(|point| (point.x - x).abs() < 1e-9 && (point.y - y).abs() < 1e-9).unwrap()
    }

    /// The face of `faces` with the points above all of `corners`.
    fn face(cage: &Cage, faces: &[Vec<usize>], corners: &[[f64; 2]]) -> usize {
        faces.iter().position(|face| corners.iter().all(|&[x, y]| face.contains(&at(cage, x, y)))).unwrap()
    }

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin.
    fn sheet() -> Cage {
        let sheet = primitive("plane", 40.0, 4).unwrap();
        assert!(sheet.points.iter().all(|point| point.z == 0.0 && point.x.abs().max(point.y.abs()) <= 20.0));
        sheet
    }

    /// `base` with the face from (-10, -10) to (0, 0) split into four: its five new points are
    /// controls of level 1, and the evaluator has every face split.
    fn refined(base: Cage) -> Hierarchy {
        let leaf = face(&base, &base.faces, &[[-10.0, -10.0], [0.0, 0.0]]);
        let refined = Hierarchy::new(base).unwrap().subdivide(&[leaf], [2, 2]).unwrap();
        assert_eq!((refined.depth, refined.controls.len()), (1, 30));
        refined
    }

    fn all(hierarchy: &Hierarchy) -> Vec<(usize, f64)> {
        hierarchy.controls.keys().map(|&id| (id, 1.0)).collect()
    }

    /// One full step of Smooth for the listed points of a Form as it shows.
    fn smooth(cage: &Cage, hierarchy: Option<&Hierarchy>, moving: &[usize]) -> Vec<(usize, Vec3)> {
        let moving: Vec<_> = moving.iter().map(|&id| (id, 1.0)).collect();
        smooth_points(cage, hierarchy, &cage.points, &moving, Smoothing::Smooth, 1.0, 1).unwrap()
    }

    fn close(actual: Vec3, [x, y, z]: [f64; 3]) {
        assert!(actual.dist(Vec3::new(x, y, z)) < 1e-9, "{actual:?} is not {:?}", [x, y, z]);
    }

    #[test]
    fn creases_of_an_unrefined_form_guide_and_hold_its_points() {
        let mut flat = sheet();
        let row = [-20.0, -10.0, 0.0, 10.0].map(|x| [at(&flat, x, 0.0), at(&flat, x + 10.0, 0.0)]);
        let centre = at(&flat, 0.0, 0.0);
        flat.points[centre] = Vec3::new(4.4, 0.0, 4.2);
        // No crease: to the average of the four neighbours.
        assert_eq!(smooth(&flat, None, &[centre]), [(centre, Vec3::ZERO)]);
        // On a crease along X, sharp or faint, it lies 15 mm from its crease neighbour (-10, 0)
        // and 7 from (10, 0). It slides half the difference, 4 mm, back toward the first: to
        // 11/15 of the way from there.
        for sharpness in [10.0, 0.5] {
            let creased = flat.with_creases(&row, &[], sharpness).unwrap();
            let [(id, to)] = smooth(&creased, None, &[centre])[..] else { panic!("one point moves") };
            assert_eq!(id, centre);
            close(to, [-10.0 + 14.4 * 11.0 / 15.0, 0.0, 4.2 * 11.0 / 15.0]);
        }
        // A sharp point stays.
        let sharp = flat.with_creases(&[], &[centre], 10.0).unwrap();
        assert_eq!(smooth(&sharp, None, &[centre]), []);
    }

    #[test]
    fn on_a_flat_refined_form_only_the_rim_controls_beside_its_rounded_corners_step() {
        let hierarchy = refined(sheet());
        let cage = hierarchy.evaluate().unwrap();
        // The eight rim controls beside the sheet's corners: a corner is shown where the surface
        // rounds it, 1.25 mm inside its level's corner along each side.
        let corner = at(&cage, -18.75, -18.75);
        let beside_corner = |id: &usize| {
            [cage.points[*id].x.abs(), cage.points[*id].y.abs()] == [10.0, 20.0]
                || [cage.points[*id].x.abs(), cage.points[*id].y.abs()] == [20.0, 10.0]
        };
        let (beside, others): (Vec<_>, Vec<_>) = all(&hierarchy).into_iter().partition(|(id, _)| beside_corner(id));
        assert_eq!((hierarchy.controls.get(&corner), beside.len()), (Some(&0), 8));
        for mode in [Smoothing::Smooth, Smoothing::EvenOut] {
            // The 22 others: the four controls in the middle of the refined face's sides have
            // three shown neighbours each, and one more in their level.
            assert_eq!(smooth_points(&cage, Some(&hierarchy), &cage.points, &others, mode, 1.0, 3).unwrap(), []);
            // (-10, -20) lies between the shown corner and (0, -20), nearer the corner: 8.75 mm
            // along the rim and 1.25 across from it, √78.125, and 10 mm from (0, -20). It slides
            // half the difference toward (0, -20), along the straight rim.
            let stepped = smooth_points(&cage, Some(&hierarchy), &cage.points, &beside, mode, 1.0, 1).unwrap();
            let moved = stepped.iter().find(|(id, _)| *id == at(&cage, -10.0, -20.0)).unwrap().1;
            close(moved, [-10.0 + (10.0 - 78.125_f64.sqrt()) / 2.0, -20.0, 0.0]);
            // That is 0.58 mm along the rim.
            assert!((moved.x + 9.4194).abs() < 1e-4 && stepped.len() == 8);
        }
    }

    #[test]
    fn a_control_of_a_coarser_level_steps_toward_the_controls_of_its_level() {
        let mut hierarchy = refined(sheet());
        let centre = at(&hierarchy.base, 0.0, 0.0);
        hierarchy.add_deltas(&[centre], &[Vec3::new(0.0, 0.0, 3.2)]).unwrap();
        let cage = hierarchy.evaluate().unwrap();
        // One split shows a lifted control at 9/16 of its lift and its four neighbours at 3/32.
        close(cage.points[centre], [0.0, 0.0, 1.8]);
        close(cage.points[at(&hierarchy.base, 10.0, 0.0)], [10.0, 0.0, 0.3]);
        // The step ends at the height of those neighbours. The nearest points of the evaluator,
        // 5 mm away, are at 3/8 of the lift: 1.2 mm.
        let [(id, to)] = smooth(&cage, Some(&hierarchy), &[centre])[..] else { panic!("one point moves") };
        assert_eq!(id, centre);
        close(to, [0.0, 0.0, 0.3]);
    }

    #[test]
    fn a_base_crease_of_a_refined_form_guides_the_controls_on_it() {
        let flat = sheet();
        let row = [-20.0, -10.0, 0.0, 10.0].map(|x| [at(&flat, x, 0.0), at(&flat, x + 10.0, 0.0)]);
        let centre = at(&flat, 0.0, 0.0);
        // A crease of sharpness 1 or less has faded in the evaluator of the refined Form, and
        // still guides the control of level 0. One split shows a control on a crease that is
        // still sharp there at 3/4 of its move and its crease neighbours at 1/8 of it; a crease
        // of sharpness 0.5 shows them halfway to 9/16 and 3/32, as without a crease.
        for (sharpness, shown, beside) in [(10.0, 0.75, 0.125), (1.0, 0.75, 0.125), (0.5, 0.65625, 0.109375)] {
            let mut hierarchy = refined(flat.with_creases(&row, &[], sharpness).unwrap());
            hierarchy.add_deltas(&[centre], &[Vec3::new(8.0, 0.0, 4.0)]).unwrap();
            let cage = hierarchy.evaluate().unwrap();
            close(cage.points[centre], [8.0 * shown, 0.0, 4.0 * shown]);
            close(cage.points[at(&flat, 10.0, 0.0)], [10.0 + 8.0 * beside, 0.0, 4.0 * beside]);
            // Seen from the middle of its crease neighbours the control lies `aside` along the
            // crease and half as far up. It slides half the difference of the two distances back
            // toward the farther.
            let aside = 8.0 * (shown - beside);
            let (far, near) = (cad_geom::det::hypot(10.0 + aside, aside / 2.0), cad_geom::det::hypot(10.0 - aside, aside / 2.0));
            let kept = (far + near) / (2.0 * far);
            let [(id, to)] = smooth(&cage, Some(&hierarchy), &[centre])[..] else { panic!("one point moves at sharpness {sharpness}") };
            assert_eq!(id, centre);
            close(to, [8.0 * beside - 10.0 + (10.0 + aside) * kept, 0.0, 4.0 * beside + aside / 2.0 * kept]);
        }
    }

    #[test]
    fn a_control_stays_where_its_level_shows_another_crease_or_rim_than_the_form() {
        let mut hierarchy = refined(sheet());
        let centre = at(&hierarchy.base, 0.0, 0.0);
        hierarchy.add_deltas(&[centre], &[Vec3::new(0.0, 0.0, 3.2)]).unwrap();
        let cage = hierarchy.evaluate().unwrap();
        // A crease drawn on the refined Form runs through the centre, a control of level 0, where
        // there is none.
        let crease = [[at(&cage, -5.0, 0.0), centre], [centre, at(&cage, 5.0, 0.0)]];
        let creased = hierarchy.with_evaluator(&cage.with_creases(&crease, &[], 10.0).unwrap()).unwrap();
        assert_eq!(smooth(&creased.evaluate().unwrap(), Some(&creased), &[centre]), []);
        // The centre made a sharp point on the refined Form: level 0 does not know it.
        let sharp = hierarchy.with_evaluator(&cage.with_creases(&[], &[centre], 10.0).unwrap()).unwrap();
        assert_eq!(smooth(&sharp.evaluate().unwrap(), Some(&sharp), &[centre]), []);
        // A wall drawn up from the rim between (-10, -20) and (10, -20). The control (0, -20)
        // between them is a rim point of level 0, which has no wall, and none of the Form. Slid
        // along the rim it would come back; at the foot of the wall it stays.
        let foot = [-10.0, 0.0].map(|x| [at(&cage, x, -20.0), at(&cage, x + 10.0, -20.0)]);
        let middle = foot[0][1];
        let (walled, _) = hierarchy.extrude_edges(&foot, Vec3::new(0.0, 0.0, 5.0)).unwrap();
        for (form, moves) in [(&hierarchy, true), (&walled, false)] {
            let mut slid = form.clone();
            slid.add_deltas(&[middle], &[Vec3::new(2.0, 0.0, 0.0)]).unwrap();
            assert_eq!(!smooth(&slid.evaluate().unwrap(), Some(&slid), &[middle]).is_empty(), moves);
        }
        // A point of sharpness 1 on the base: it has faded in the evaluator and still holds.
        let mut faint = refined(sheet().with_creases(&[], &[centre], 1.0).unwrap());
        faint.add_deltas(&[centre], &[Vec3::new(0.0, 0.0, 3.2)]).unwrap();
        let shown = faint.evaluate().unwrap();
        assert!(shown.vertex_creases.is_empty() && shown.points[centre].z > 1.0);
        assert_eq!(smooth(&shown, Some(&faint), &[centre]), []);
    }

    #[test]
    fn deleted_faces_of_a_refined_form_leave_a_rim() {
        let mut hierarchy = refined(sheet());
        let layout = hierarchy.layout().unwrap();
        let cage = hierarchy.evaluate().unwrap();
        // Of the four small faces, delete the two from (-10, -5) to (0, 0).
        let small = [-10.0, -5.0].map(|x| face(&cage, &layout.faces, &[[x, -5.0], [x + 5.0, 0.0]]));
        hierarchy = hierarchy.delete_faces(&small).unwrap();
        let [middle, end, centre, corner] = [[-5.0, -5.0], [0.0, -5.0], [0.0, 0.0], [-10.0, -10.0]].map(|[x, y]| at(&cage, x, y));
        let moved = |id: usize, by: [f64; 3]| {
            let mut moved = hierarchy.clone();
            moved.add_deltas(&[id], &[Vec3::new(by[0], by[1], by[2])]).unwrap();
            let cage = moved.evaluate().unwrap();
            (smooth(&cage, Some(&moved), &[id]), cage)
        };
        // The middle of the refined face is now on the long side of the hole, between its rim
        // neighbours (-10, -5) and (0, -5). Slid toward the second by 1 mm and lifted by 2, it
        // lies √40 from the first and √20 from the second: it slides half the difference back
        // toward the first. Off the rim it would come down.
        let kept = (1.0 + 0.5_f64.sqrt()) / 2.0;
        let (stepped, _) = moved(middle, [1.0, 0.0, 2.0]);
        let [(id, to)] = stepped[..] else { panic!("one point moves") };
        assert_eq!(id, middle);
        close(to, [-10.0 + 6.0 * kept, -5.0, 2.0 * kept]);
        // The end of that side is a corner of the hole, and stays wherever it is slid to.
        assert_eq!(moved(end, [-1.0, 0.0, 0.0]).0, []);
        // The centre of the sheet is a control of level 0, where the face with the hole is whole:
        // it lies on the rim of the Form and on no rim of its level, and stays.
        assert_eq!(moved(centre, [1.6, 0.0, 0.0]).0, []);
        // The opposite corner of that face lies on no rim, and steps to the average of its four
        // neighbours of level 0.
        let (stepped, cage) = moved(corner, [0.0, 0.0, 3.2]);
        let around = [[-20.0, -10.0], [0.0, -10.0], [-10.0, -20.0], [-10.0, 0.0]].map(|[x, y]| cage.points[at(&cage, x, y)]);
        let average = around.iter().fold(Vec3::ZERO, |sum, point| sum + *point) / 4.0;
        let [(id, to)] = stepped[..] else { panic!("one point moves") };
        assert_eq!(id, corner);
        assert!(cage.points[corner].z > average.z + 1.0);
        close(to, [average.x, average.y, average.z]);
    }

    #[test]
    fn the_rim_of_a_capped_opening_is_a_rim_like_any_other() {
        let hierarchy = refined(sheet());
        let cage = hierarchy.evaluate().unwrap();
        let small = face(&cage, &hierarchy.layout().unwrap().faces, &[[-5.0, -5.0], [0.0, 0.0]]);
        let middle = at(&cage, -5.0, -5.0);
        // The small face from (-5, -5) to (0, 0) deleted, or erased and capped. Its corner
        // (-5, -5), pushed into the opening, is no corner of the rim any more (the rim turns by
        // 70 degrees there) and lies nearer to (0, -5) than to (-5, 0): it steps along the rim,
        // with the cap as without.
        let [open, capped] = [hierarchy.delete_faces(&[small]).unwrap(), hierarchy.erase_and_cap(&[small]).unwrap()].map(|mut form| {
            form.add_deltas(&[middle], &[Vec3::new(1.0, 0.5, 0.0)]).unwrap();
            let cage = form.evaluate().unwrap();
            smooth(&cage, Some(&form), &[middle])
        });
        assert!(capped.len() == 1 && capped[0].1.dist(Vec3::new(-4.0, -4.5, 0.0)) > 0.1, "{capped:?}");
        assert_eq!(capped, open);
    }

    #[test]
    fn the_corners_of_a_collapsed_side_stay() {
        // One face split in two, and the left half in two again; then the free side of the left
        // quarter collapsed to its middle, which makes that point a control.
        let mut hierarchy =
            Hierarchy::new(primitive("plane", 8.0, 1).unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap().subdivide(&[2], [2, 1]).unwrap();
        let quad = hierarchy.layout().unwrap().faces[1].clone();
        let ends = [quad[3], quad[0]];
        let free = hierarchy.clone();
        hierarchy.reserve_boundary_collapse(ends).unwrap();
        let site = hierarchy.layout().unwrap().collapse.unwrap();
        // Slid along the rim toward one end, the point would step back to the middle of its rim
        // neighbours; as the tip of the collapsed side it stays, and so do the other two corners.
        let cage = hierarchy.evaluate().unwrap();
        let slide = (cage.points[ends[0]] - cage.points[site.point]) * 0.4;
        assert!(slide.len() > 0.1);
        for (form, moves) in [(&free, true), (&hierarchy, false)] {
            let mut slid = form.clone();
            slid.controls.entry(site.point).or_insert(hierarchy.controls[&site.point]);
            slid.add_deltas(&[site.point], &[slide]).unwrap();
            let cage = slid.evaluate().unwrap();
            assert_eq!(!smooth(&cage, Some(&slid), &site.boundary).is_empty(), moves);
        }
    }
}
