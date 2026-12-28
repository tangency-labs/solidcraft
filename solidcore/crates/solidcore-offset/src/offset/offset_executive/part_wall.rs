//! Not upstream: a wall whose inset closes up over a part of its length only
//! (solidcraft#38871).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event** is `short_wall`'s: a wall P runs from a reentrant corner, with N1, to a convex
//! one, with N2, and past one distance its inset P' has shrunk to nothing between N1' and N2',
//! which meet each other instead. `short_wall` takes the whole of P out. Two slots that cross at
//! different heights leave a wall that is this short over the lower slot's height only, and goes
//! on past it above: P stays, the insets of N1 and N2 are not made to meet, N2' is trimmed where
//! P' crosses it, far past N1', and the piece of N2' that bounds the hollow is missing. N1' then
//! runs on, and the wall beside N2 comes out thinner than asked.
//!
//! **What is done.** Carried on past the reentrant corner, N1 meets N2 and cuts a sliver of
//! material off between P, N1 and N2, over the height where P is short. The solid without that
//! sliver has the same inset: the sliver lies between N1' and N2' moved back, so moved out by
//! `d` it reaches nothing the insets of N1 and N2 do not. In it N1 and N2 meet at one corner.
//! So the hollow is made from the body without its slivers, and taken from the body itself.
//!
//! It is only done where the shell without it is refused, or its hollow is measured nearer than
//! `d` to the body's walls ([`too_near`], [`wall_room::wall_measured`]): a shell that comes out
//! right stays as it is.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::consumed::{faces_on_planes, openings_area, plane, same_plane, tolerance_area};
use super::eliminated_strip::line_trim;
use super::short_wall::{closing, Closing};
use crate::boolean::api_brep::boolean_difference;
use crate::error::{ignored, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::geom_utility::p2::segment_segment_closest_point;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{det, Point3};
use crate::offset::wall_room::{self, Measured};
use crate::primitive::api_primitives::create_wedge;
use crate::query::api_queries::{closest_to_points, face_classify_uv, face_parameters_at_point};
use crate::query::brep::BrepClassifier;
use crate::topology::brep::{p1 as bp1, p5 as bp5};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::part_wall";

/// How many times the body's tolerance a point must lie nearer than the wall to be too near.
const CLEAR: f64 = 10.0;

/// The most slivers cut off one body.
const MOST_CUTS: usize = 64;

/// The most checks of the kernel the shell without the slivers may take, a second try
/// ([`super::second_try`]): twice what the largest of 104 blocks with slots that one built took,
/// 999,120 with 40 cuts. The 99 with two or three slots took up to 206,421.
pub(super) const SECOND_TRY_POLLS: u64 = 2_000_000;

/// The sine of the tangency tolerance the offset takes two walls for one smooth wall within.
fn parallel() -> f64 {
    det::sin(crate::offset::offset_geometry_creation::OffsetGeometryCreation::default_tangency_tol_radians())
}

/// The walls of `b`, the faces `open` left out, whose inset by `d` closes up between two of
/// their straight edges, but not `short_wall`'s: a face of four edges that closes as a whole.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations but operation failures, and the
/// cancel token.
pub(super) fn find(k: &Kernel, b: &mut Brep, open: &[FaceId], d: f64) -> Result<Vec<Closing>> {
    find_in(k, b, open, d, true)
}

fn find_in(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    d: f64,
    parts_only: bool,
) -> Result<Vec<Closing>> {
    let mut kept = Vec::new();
    for c in closings(k, b, open, d, parts_only)? {
        // The neighbour carried on meets the other one on its face, not past its end: there that
        // one closes up before this wall does.
        if on_face(k, b, c.beside, c.corners[2] + c.along * (c.height / 2.0))? {
            kept.push(c);
        }
    }
    Ok(kept)
}

/// The walls of [`find_in`], those among them beside a neighbour that closes up before they do.
fn closings(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    d: f64,
    parts_only: bool,
) -> Result<Vec<Closing>> {
    let parallel = parallel();
    let mut found = Vec::new();
    for p in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if open.contains(&p) {
            continue;
        }
        let edges = face_edges(b, p)?;
        if edges.len() < 4 || (parts_only && edges.len() == 4) {
            continue;
        }
        let mut sides: Vec<(EdgeId, FaceId)> = Vec::new();
        for e in edges {
            let faces = edge::faces(b, e, None)?;
            let [f, g] = faces.as_slice() else { continue };
            let n = if *f == p { *g } else { *f };
            if n != p && !open.contains(&n) {
                sides.push((e, n));
            }
        }
        for (i, &one) in sides.iter().enumerate() {
            for &two in sides.iter().skip(i.saturating_add(1)) {
                if one.1 == two.1 {
                    continue;
                }
                let Some(c) = ignored(closing(k, b, p, [one, two], d, parallel))?.flatten() else {
                    continue;
                };
                // the wall runs from the one edge to the other, not on their outer sides
                let middle = (c.corners[0] + c.corners[1]) * 0.5 + c.along * (c.height / 2.0);
                if on_face(k, b, p, middle)? {
                    found.push(c);
                }
            }
        }
    }
    Ok(found)
}

/// Whether `p` lies on face `f`, its boundary among it.
fn on_face(k: &Kernel, b: &mut Brep, f: FaceId, p: Point3) -> Result<bool> {
    let within = CLEAR * b.tolerance();
    let Some(uv) = ignored(face_parameters_at_point(k, b, f, p, within))?.flatten() else {
        return Ok(false);
    };
    let class = ignored(face_classify_uv(k, b, f, uv))?;
    Ok(matches!(
        class,
        Some(PointClassType::Face | PointClassType::Edge | PointClassType::Vertex)
    ))
}

/// The body `b` with the slivers beside its closing walls cut off, and its faces `open` found
/// again on their planes; `None` where none is cut: there is no such wall, or its sliver is no
/// prism between planes (and a hole's wall) with square ends, or an opening would change.
///
/// # Errors
///
/// Those of [`find`], the cut and the volumes but operation failures.
pub(super) fn without_slivers(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    d: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let mut planes = Vec::new();
    for &f in open {
        let Some(p) = plane(b, f)? else {
            return Ok(None);
        };
        if !planes.iter().any(|&q| same_plane(p, q)) {
            planes.push(p);
        }
    }
    // each plane holds the open faces only: an opening is found again by its plane
    for f in bp1::faces(b, None)? {
        if !open.contains(&f)
            && plane(b, f)?.is_some_and(|p| planes.iter().any(|&q| same_plane(p, q)))
        {
            return Ok(None);
        }
    }
    let mut source = b.clone_standing_for_self_keeping_definitions()?;
    let mut openings = open.to_vec();
    let mut changed = false;
    for _ in 0..MOST_CUTS {
        let mut next = None;
        for c in find_in(k, &mut source, &openings, d, false)? {
            if let Some(cut) = ignored(cut_off(k, &source, &c))?.flatten() {
                next = Some(cut);
                break;
            }
        }
        let Some(mut cut) = next else { break };
        let Some(found) = faces_on_planes(&cut, &planes)? else {
            return Ok(None);
        };
        // an opening on the sliver's own end would gain its section
        let spare =
            openings_area(k, &mut source, &openings)? * (1.0 + 1e-9) + tolerance_area(&source);
        if openings_area(k, &mut cut, &found)? > spare {
            return Ok(None);
        }
        source = cut;
        openings = found;
        changed = true;
    }
    Ok(changed.then_some((source, openings)))
}

/// `source` without the sliver of `c`, certified by the volume that goes; `None` where the
/// sliver is not one this makes, or something else goes.
fn cut_off(k: &mut Kernel, source: &Brep, c: &Closing) -> Result<Option<Brep>> {
    let Some(area) = c.sliver else {
        return Ok(None);
    };
    let [one, two, tip] = c.corners;
    let Ok(x) = (two - one).unitize() else {
        return Ok(None);
    };
    let Ok(y) = (tip - one - x * (tip - one).dot(x)).unitize() else {
        return Ok(None);
    };
    let far = c.along * c.height;
    if !square_end(source, one, two, c)? || !square_end(source, one + far, two + far, c)? {
        return Ok(None);
    }
    // the wedge stands on its own axes' third direction
    let foot = if x.cross(y).dot(c.along) > 0.0 {
        one
    } else {
        one + far
    };
    let at = (tip - one).dot(x);
    let mut tool = create_wedge(
        k,
        Point3::ZERO,
        [one.distance(two), (tip - one).dot(y), c.height],
        [at, at],
        [0.0, c.height],
    )?;
    bp5::transform(
        k,
        &mut tool,
        &Axis2Placement::from_stored(foot, x, y),
        None,
        false,
    )?;
    let mut before = source.clone_standing_for_self_keeping_definitions()?;
    let private = source.clone_standing_for_self_keeping_definitions()?;
    let mut cut = super::cancel::privately(k, |k| boolean_difference(k, private, tool))?;
    let (v0, v1) = (
        brep_volume_default(k, &mut before, 1e-10)?,
        brep_volume_default(k, &mut cut, 1e-10)?,
    );
    let gone = (v0 - v1) - area * c.height;
    if gone.is_nan() || gone.abs() > 1e-9 * v0.abs() {
        return Ok(None);
    }
    cut.refresh_cached_topology();
    Ok(Some(cut))
}

/// Whether the shorter of `c`'s two edges ends on a plane face square to it at `one` or `two`,
/// the ends of the part where they run beside each other: the sliver ends there too, on that
/// plane.
fn square_end(b: &Brep, one: Point3, two: Point3, c: &Closing) -> Result<bool> {
    let near = CLEAR * b.tolerance();
    for v in bp1::vertices(b, None)? {
        let at = vertex::point(b, v)?;
        if at.distance(one) > near && at.distance(two) > near {
            continue;
        }
        for e in vertex::edges(b, v, None)? {
            for f in edge::faces(b, e, None)? {
                if plane(b, f)?.is_some_and(|p| p.normal.cross(c.along).length() <= c.slack) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// A point of the hollow of the inward shell `made` of `b` nearer than `d` to one of its walls
/// (the faces not in `open`): where N1' runs on past N2' beside one of `parts`, or anywhere the
/// hollow's edges are measured ([`wall_room::wall_measured`]). `None` is no claim.
///
/// # Errors
///
/// Those of the copies, the classifiers and the measurements but operation failures.
pub(super) fn too_near(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    d: f64,
    parts: &[Closing],
) -> Result<Option<Point3>> {
    let slack = CLEAR * b.tolerance().max(made.tolerance());
    let mut tried = Vec::new();
    for c in parts {
        let between = c.on[0] + c.on[1];
        let Ok(way) = between.unitize() else { continue };
        // half the angle between the two insets: how fast the way between them leaves N2'
        let sine = way.cross(c.on[1]).length();
        let mut far = d;
        while far * sine > 2.0 * slack {
            for part in [0.5, 0.125, 0.875] {
                tried.push(c.met + way * far + c.along * (c.height * part));
            }
            far /= 2.0;
        }
    }
    let hollow = hollow_points(k, b, made, tried)?;
    if let Some(at) = wall_room::first_too_near(k, b, open, &hollow, d - slack, slack)? {
        return Ok(Some(at));
    }
    let beside = edges_too_near(k, b, made, open, d - slack)?;
    if let Some(at) = wall_room::first_too_near(k, b, open, &beside, d - slack, slack)? {
        return Ok(Some(at));
    }
    Ok(match wall_room::wall_measured(k, b, made, open, d)? {
        Measured::Thin(at) => Some(at),
        Measured::Kept | Measured::Unknown => None,
    })
}

/// Where the wall of the inward shell `made` of `b` lost its corner beside a wall whose inset by
/// `d` closes up, the faces `open` open; `None` where it has them all.
///
/// The insets of that wall and of its neighbour N1 at its reentrant corner, an edge of the body,
/// meet in a corner of the hollow (`Closing::square`), and the material between them and the
/// body's edge stays. Past it lies the wall beside N2, so where the insets of N1 and N2 meet
/// instead, nothing is lost. Where N2 closes up as well, its wall can end before that corner, and
/// the hollow made without the slivers then runs on past it.
///
/// # Errors
///
/// Those of the walls' search and the classifiers but operation failures.
pub(super) fn corner_lost(
    k: &Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    d: f64,
) -> Result<Option<Point3>> {
    let step = 2.0 * CLEAR * b.tolerance().max(made.tolerance());
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let mut inside = Vec::new();
    for c in closings(k, &mut read, open, d, false)? {
        let Some(square) = c.square else { continue };
        let Ok(back) = (c.corners[0] - square).unitize() else {
            continue;
        };
        inside.push(square + back * step + c.along * (c.height / 2.0));
    }
    Ok(hollow_points(k, b, made, inside)?.into_iter().next())
}

/// How far each of `points` is from the nearest face of `b`, `None` where that is not found.
fn distances(k: &mut Kernel, b: &Brep, points: &[Point3]) -> Result<Vec<Option<f64>>> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let mut body = b.clone_standing_for_self()?;
    let faces = bp1::faces(b, None)?;
    let near = ignored(closest_to_points(
        k,
        &mut body,
        BrepId::from_index(0),
        &faces,
        points,
    ))?;
    near.unwrap_or_default()
        .into_iter()
        .map(|near| Ok(ignored(near)?.map(|n| n.distance)))
        .collect()
}

/// The points of the straight edges of `made`'s hollow, those off the faces of `b`, that a straight
/// edge of a face not in `open` passes nearer than `room`. Where two edges pass each other the
/// nearest points lie inside both, and neither edge's ends or quarters need be near the other body
/// ([`wall_room::wall_measured`] measures those).
fn edges_too_near(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    room: f64,
) -> Result<Vec<Point3>> {
    let mut ribs = Vec::new();
    for e in bp1::edges(made, None)? {
        ribs.extend(line_trim(made, e)?.map(|[(p, _), (q, _)]| [p, q]));
    }
    let middles: Vec<Point3> = ribs.iter().map(|[p, q]| (*p + *q) * 0.5).collect();
    let near = distances(k, b, &middles)?;
    let on = CLEAR * b.tolerance().max(made.tolerance());
    let mut rims = Vec::new();
    for f in bp1::faces(b, None)? {
        if open.contains(&f) {
            continue;
        }
        for e in face_edges(b, f)? {
            rims.extend(line_trim(b, e)?.map(|[(p, _), (q, _)]| [p, q]));
        }
    }
    let mut found = Vec::new();
    for ([p, q], near) in ribs.into_iter().zip(near) {
        k.check_cancelled(OP)?;
        // (an edge on a face of the body, a wall's or an opening's rim, does not bound the hollow
        // alone: where two open faces meet, the rim's edge along both is as short as the wall is
        // thick and begins on a wall)
        if near.is_none_or(|near| near <= on) {
            continue;
        }
        for &[r, s] in &rims {
            let Some(hits) = ignored(segment_segment_closest_point(p, q, r, s, 0.0))? else {
                continue;
            };
            if hits.count > 0 && hits.distances[0] < room {
                found.push(p + (q - p) * hits.params1[0]);
            }
        }
    }
    Ok(found)
}

/// Those of `points` that lie in the material of `b` and in none of `made`'s.
fn hollow_points(k: &Kernel, b: &Brep, made: &Brep, points: Vec<Point3>) -> Result<Vec<Point3>> {
    use super::cavity::material_at;
    use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
    let mut in_body = BrepClassifier::of_brep(b);
    let mut in_made = BrepClassifier::of_brep(made);
    let body_zone = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let made_zone = brep_zone_tol_3d(k, made, SmallTopoType::NormalSize);
    let mut kept = Vec::new();
    for p in points {
        k.check_cancelled(OP)?;
        if material_at(k, &mut in_made, made_zone, p)? == Some(false)
            && material_at(k, &mut in_body, body_zone, p)? == Some(true)
        {
            kept.push(p);
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::super::p2::{shell_brep_simple, OffsetOptions, ShellOptions};
    use super::*;
    use crate::boolean::api_brep::boolean_union;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::create_box;

    /// A 20 x 20 x 10 block with two steps cut in from x = 20: one from x = 10 and up to y = 10,
    /// through the whole height, and one over the lowest 4 only that runs on from it, its side
    /// leaning back from (12, 10) to (9, 19). The first step's end wall y = 10 is 2 long there,
    /// between its corner (10, 10) and that side, and goes on to x = 20 above.
    fn stepped(k: &mut Kernel) -> Brep {
        let block = create_box(k, Point3::ZERO, 20.0, 20.0, 10.0).unwrap();
        let far = create_box(k, Point3::new(10.0, -1.0, -1.0), 11.0, 11.0, 12.0).unwrap();
        let corner = Point3::new(12.0, 10.0, -1.0);
        let near = create_wedge(k, corner, [30.0, 9.0, 5.0], [-3.0, 30.0], [0.0, 5.0]).unwrap();
        let both = boolean_union(k, far, near).unwrap();
        boolean_difference(k, block, both).unwrap()
    }

    /// Inset by `d`, the short wall runs from x = 10 - d to the side's inset at y = 10 + d, that
    /// is x = 12 - d / 3 - d sqrt(10) / 3: it is 2 - d (sqrt(10) - 2) / 3 long, nothing from
    /// d = 5.1626. The step's own side x = 10 carried on meets the leaning one at (10, 16), so
    /// the sliver is 2 x 6 / 2 = 6 mm2 and 4 high, and their insets at 5.3 meet at x = 4.7,
    /// y = 16 - 5.3 (sqrt(10) - 3).
    #[test]
    fn a_wall_short_over_a_part_of_its_height_loses_its_sliver_from_its_distance_on() {
        let mut k = Kernel::default();
        let mut b = stepped(&mut k);
        assert!(find(&k, &mut b, &[], 5.1).unwrap().is_empty());
        let found = find(&k, &mut b, &[], 5.3).unwrap();
        let [c] = found.as_slice() else {
            panic!("one wall closes: {found:?}");
        };
        let met = Vec3::new(4.7, 16.0 - 5.3 * (10.0_f64.sqrt() - 3.0), c.met.z);
        assert!(c.met.distance(met) < 1e-9, "{c:?}");
        assert!(c.sliver.is_some_and(|s| (s - 6.0).abs() < 1e-9), "{c:?}");
        assert!((c.height - 4.0).abs() < 1e-9, "{c:?}");

        assert!(without_slivers(&mut k, &b, &[], 5.1).unwrap().is_none());
        let (mut cut, open) = without_slivers(&mut k, &b, &[], 5.3).unwrap().unwrap();
        assert!(open.is_empty());
        let gone = brep_volume_default(&k, &mut b, 1e-10).unwrap()
            - brep_volume_default(&k, &mut cut, 1e-10).unwrap();
        assert!((gone - 24.0).abs() < 1e-8, "{gone}");
    }

    /// The ceiling z = 4 of the lower step open: the sliver ends on its plane, so without it the
    /// opening would be larger, and it is left.
    #[test]
    fn a_sliver_that_ends_on_an_open_face_is_left() {
        let mut k = Kernel::default();
        let b = stepped(&mut k);
        let mut ceiling = Vec::new();
        for f in bp1::faces(&b, None).unwrap() {
            let p = plane(&b, f).unwrap().unwrap();
            if p.normal.z < -0.5 && (p.origin.z - 4.0).abs() < 1e-9 {
                ceiling.push(f);
            }
        }
        assert_eq!(ceiling.len(), 1);
        assert!(without_slivers(&mut k, &b, &ceiling, 5.3)
            .unwrap()
            .is_none());
    }

    /// A slot's box: a corner of its plan, the two corners beside it, its floor and its height.
    type Slot = ([[f64; 2]; 3], f64, f64);

    /// A block 30 x 24 x 20 with `slots` cut into it.
    fn slotted(k: &mut Kernel, slots: [Slot; 3]) -> Brep {
        let mut block = create_box(k, Point3::ZERO, 30.0, 24.0, 20.0).unwrap();
        for ([at, x, y], z, height) in slots {
            let [at, x, y] = [at, x, y].map(|[u, v]| Point3::new(u, v, z));
            let (long, wide) = (at.distance(x), at.distance(y));
            let mut slot = create_box(k, Point3::ZERO, long, wide, height).unwrap();
            let [x, y] = [x, y].map(|p| (p - at).unitize().unwrap());
            let place = Axis2Placement::from_stored(at, x, y);
            bp5::transform(k, &mut slot, &place, None, false).unwrap();
            block = boolean_difference(k, block, slot).unwrap();
        }
        block
    }

    /// The faces of `b` flat at the height `z`.
    fn flat_at(b: &Brep, z: f64) -> Vec<FaceId> {
        let mut flat = Vec::new();
        for f in bp1::faces(b, None).unwrap() {
            let mut corners = face_edges(b, f)
                .unwrap()
                .into_iter()
                .flat_map(|e| {
                    let (v, w) = edge::start_end_vertices(b, e).unwrap();
                    [v, w]
                })
                .flatten();
            if corners.all(|v| (vertex::point(b, v).unwrap().z - z).abs() < 1e-9) {
                flat.push(f);
            }
        }
        flat
    }

    /// The shell of `b`, 2 thick, and how many shells it took.
    fn shelled(k: &mut Kernel, b: &Brep, open: &[FaceId], touching: bool) -> (Result<Brep>, u64) {
        let options = ShellOptions {
            offset: OffsetOptions {
                distance: -2.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: true,
        };
        let before = k.work_counters.shells();
        let made = if touching {
            k.with_touching_wall_rules(|k| shell_brep_simple(k, b, options, open))
        } else {
            shell_brep_simple(k, b, options, open)
        };
        (made, k.work_counters.shells() - before)
    }

    /// Beside slots that cross at different heights a shell gets one second try, which makes the
    /// shell once, or twice where its short walls are left alone too: the block of
    /// solidcraft#38871, which it builds, and one with the floor of its lower slots open too, which
    /// it does not. By the rules for a touching wall, a second try themselves, there is none.
    #[test]
    fn a_second_try_starts_no_other() {
        let first: [Slot; 3] = [
            ([[25.0, 2.0], [35.0, 2.0], [25.0, 22.0]], 9.0, 3.0),
            (
                [
                    [18.839_745_962_155_61, 12.669_872_981_077_805],
                    [36.160_254_037_844_39, 2.669_872_981_077_807],
                    [23.839_745_962_155_61, 21.330_127_018_922_195],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [20.035_494_925_742_91, 29.904_143_758_586_955],
                    [32.714_042_777_963_9, 2.714_910_147_487_451],
                    [27.285_957_222_036_11, 33.285_089_852_512_55],
                ],
                9.0,
                2.0,
            ),
        ];
        let second: [Slot; 3] = [
            (
                [
                    [25.150_395, 1.208_177],
                    [34.278_727, 1.208_177],
                    [25.150_395, 21.321_973],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [18.807_669_660_063_69, 11.374_907_804_820_976],
                    [35.559_438_017_922_02, 3.455_192_712_608_841_5],
                    [23.210_829_982_077_986, 20.688_465_287_391_153],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [21.948_428_553_317_882, 30.741_760_747_200_38],
                    [32.264_938_295_629_236, 2.571_392_862_900_487_4],
                    [29.598_403_704_370_767, 33.543_323_137_099_51],
                ],
                10.0,
                1.0,
            ),
        ];
        for (slots, floor_open) in [(first, false), (second, true)] {
            let mut k = Kernel::default();
            let block = slotted(&mut k, slots);
            let mut open = flat_at(&block, 0.0);
            assert_eq!(open.len(), 1);
            if floor_open {
                open.extend(flat_at(&block, 9.0));
                assert_eq!(open.len(), 2);
            }
            let (made, tries) = shelled(&mut k, &block, &open, false);
            assert_eq!(made.is_ok(), !floor_open, "{:?}", made.err());
            let (thin, first_try) = shelled(&mut k, &block, &open, true);
            assert!(thin.is_err(), "the first try's wall is too thin");
            k.second_tries.start(None, true);
            let (once, made_once) = shelled(&mut k, &block, &open, false);
            assert!(k.second_tries.left_out(), "it says that it left one out");
            assert!(once.is_err(), "the first try's wall is too thin");
            assert_eq!(made_once, first_try);
            let more = tries - first_try;
            assert!((1..=2).contains(&more), "{tries} shells, {first_try} first");
        }
    }
}
