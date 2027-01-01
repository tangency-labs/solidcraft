//! The shell of two round bars whose open ends part inside the wall (#41434).
//!
//! Two bars from one point that spread by a narrow angle still overlap at their far ends, so that
//! the ends, open in the shell, share an edge. Once the wall is thicker than the strip between that
//! edge and the bars' rims, the hollow does not reach the edge any more: each opening is a circle of
//! its own and the bars' insets run on round between the two. The offset gives every open face the
//! edges it had, whose ends no longer meet, and refuses the shell.
//!
//! **What is built.** The hollow is that of longer bars, whose ends stand apart, up to the ends the
//! part has: both bars are lengthened, that body is shelled as any other, and what its hollow has
//! past the part's own ends, an inner bar at each, is taken off it. The part less this hollow is the
//! shell. Its faces are recorded as an ordinary shell's are, each inner one as made from the face
//! outside it, so they get the names they have when the ends part or overlap wholly.
//!
//! **Where it declines** (`None`: the shell is refused as before). The open faces are not all the
//! flat faces of two ends, each square to the one cylinder at its rim, or no edge joins the two; the
//! part has a face that is neither flat nor a bar's side, such as a hole across them or the rim of a round
//! plate they stand on (nothing here tells which face the wall inside it was moved in from, so the shell
//! was left out in the end, after as long a wait as the first); the ends' edge does not lie in the wall
//! alone ([`solidcore_ops::measure::bar_ends_part_after`]); a flat face that is no part of the bars' ends
//! reaches past an end, where the longer bars could meet it; a step of the above is refused; or the result
//! is no valid body in as many pieces as the part, has no opening on one of the ends, or a face whose
//! outer face is not told. Bars that are not round, and one bar with a slanted cut, are such cases; the
//! offset itself has no rule for two openings that part.

use std::collections::BTreeSet;

use solidcore_ops::affine::distance_along;
use solidcore_ops::measure::{bar_ends_part_after, cosine_between, distance_to_line, line_plane_point, point_bounds_center};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{Change, FaceOrigin, FaceProv, History};
use crate::offset_backend::{ThinnerWalls, shell_and_thinner};
use crate::surface_kind::{FaceSurface, face_surface};
use crate::{BoolOp, Result, record};

/// The least cosine for two directions to be one.
const ONE_WAY: f64 = 1.0 - 1e-12;

/// The flat end of a round bar, open in the shell.
struct End {
    plane: Plane,
    /// The end's faces, all of them open.
    faces: Vec<usize>,
    centre: Vec3,
    /// The bar's axis, out of the bar.
    axis: Vec3,
    radius: f64,
}

/// The shell of `b` by walls of `wall`, open at its faces `open`, where these are the ends of two
/// round bars that part inside the wall (the module notes): with its history over `b`, each inner face
/// recorded as a piece of the face it lies inside, for [`crate::offset_backend::with_offsets`].
///
/// # Errors
/// Stopped work.
pub(crate) fn shell(b: &Body, open: &[usize], wall: f64) -> Result<Option<(Body, History)>> {
    match made(b, open, wall) {
        Err(e) if crate::smlib_boolean::stopped(&e) => Err(e),
        made => Ok(made.ok().flatten()),
    }
}

fn made(b: &Body, open: &[usize], wall: f64) -> Result<Option<(Body, History)>> {
    let Some(ends) = ends(b, open)? else { return Ok(None) };
    let Some(more) = bar_ends_part_after(ends.each_ref().map(|e| (e.centre.into(), e.axis.into(), e.radius)), wall) else { return Ok(None) };
    if reached_by_others(b, &ends) != Some(false) {
        return Ok(None);
    }
    crate::validation::validating(crate::Validation::EachStep, || {
        let mut long = b.clone();
        for end in &ends {
            let bar = crate::build::cylinder(end.centre, end.axis, end.radius, more)?;
            let Some(longer) = crate::ops::boolean(&long, &bar, BoolOp::Union)? else { return Ok(None) };
            long = longer;
        }
        let tops = ends.each_ref().map(|e| e.centre + e.axis * more);
        // Nobody sees this shell's refusal, so it tries no thinner walls for its message.
        let (shelled, notes) = shell_and_thinner(&long, &tops, wall, ThinnerWalls::Left)?;
        // A wall thicker than asked or a corner left sharp there would go unsaid here.
        if notes != solidcraft_kernel_api::ShellNotes::default() {
            return Ok(None);
        }
        let Some(mut hollow) = crate::ops::boolean(&long, &shelled, BoolOp::Cut)? else { return Ok(None) };
        for end in &ends {
            let past = crate::build::cylinder(end.centre, end.axis, end.radius - wall, more + wall)?;
            let Some(less) = crate::ops::boolean(&hollow, &past, BoolOp::Cut)? else { return Ok(None) };
            hollow = less;
        }
        if hollow.material_region_count() != 1 {
            return Ok(None);
        }
        for end in &ends {
            if flats_on(&hollow, &end.plane, b.tolerance()).is_empty() {
                return Ok(None);
            }
        }
        let Some(shell) = crate::ops::boolean(b, &hollow, BoolOp::Cut)? else { return Ok(None) };
        if !shell.validity().is_empty() || shell.material_region_count() != b.material_region_count() {
            return Ok(None);
        }
        Ok(over_the_part(&shell, b, &ends, wall)?.map(|history| (shell, history)))
    })
    .0
}

/// The two ends whose flat faces `open` are, all of them, with an edge between the two, of a part
/// whose every other face is flat or a bar's side; `None` where they are anything else.
fn ends(b: &Body, open: &[usize]) -> Result<Option<[End; 2]>> {
    let mut left: BTreeSet<usize> = open.iter().copied().collect();
    let mut found = Vec::new();
    while let Some(&first) = left.first() {
        let Some(plane) = b.planar_face(first) else { return Ok(None) };
        let on = flats_on(b, &plane, b.tolerance());
        let faces: Vec<usize> = on.iter().map(|(f, _)| *f).collect();
        let out = plane.normal();
        let all_open = on.iter().all(|(f, outward)| left.contains(f) && cosine_between((*outward).into(), out.into()) >= ONE_WAY);
        if !all_open || found.len() == 2 {
            return Ok(None);
        }
        left.retain(|f| !faces.contains(f));
        found.push((plane, faces, out));
    }
    let topology = b.topology();
    let beside = |faces: &[usize]| -> BTreeSet<usize> {
        (0..topology.edge_count()).map(|e| topology.edge_faces(e)).filter(|on| on.iter().any(|f| faces.contains(f))).flatten().collect()
    };
    let mut ends = Vec::new();
    for (plane, faces, out) in found {
        // The one cylinder beside it that runs along its normal, the material inside.
        let mut bar: Option<(Vec3, f64)> = None;
        for f in beside(&faces) {
            let Some(c) = crate::topo::cylinder_face(b, f) else { continue };
            if c.internal || cosine_between(c.axis.vec().into(), out.into()).abs() < ONE_WAY {
                continue;
            }
            let another = |(point, radius): (Vec3, f64)| {
                (radius - c.radius).abs() > b.tolerance() || distance_to_line(point.into(), out.into(), c.axis_point.into()) > b.tolerance()
            };
            if bar.is_some_and(another) {
                return Ok(None);
            }
            bar = Some((c.axis_point, c.radius));
        }
        let Some((point, radius)) = bar else { return Ok(None) };
        let Some(centre) = line_plane_point(&plane, point, out) else { return Ok(None) };
        ends.push(End { plane, faces, centre, axis: out, radius });
    }
    let Ok(ends) = <[End; 2]>::try_from(ends) else { return Ok(None) };
    let [one, two] = &ends;
    let shared = beside(&one.faces).iter().any(|f| two.faces.contains(f));
    // Every other face at either end is one of the bars' own.
    let of_the_bars = ends.iter().all(|e| beside(&e.faces).iter().all(|&f| ends.iter().any(|e| e.faces.contains(&f) || on_bar(b, f, e, 0.0))));
    // [`moved_in_from`] knows no other curved face, so a hollow with a wall inside one is dropped at the end.
    let all_told = || (0..b.face_count()).all(|f| b.planar_face(f).is_some() || ends.iter().any(|e| on_bar(b, f, e, 0.0)));
    Ok((shared && of_the_bars && all_told()).then_some(ends))
}

/// The flat faces of `body` in the plane `plane`, each with its normal out of the material. Told by
/// their own planes: the corners of an end's outer bit all lie on the edge the two ends share, so they
/// are in the other end's plane too.
fn flats_on(body: &Body, plane: &Plane, tolerance: f64) -> Vec<(usize, Vec3)> {
    let on = |f: usize| {
        let own = body.planar_face(f)?;
        let level = distance_along(plane.origin.into(), plane.normal().into(), own.origin.into());
        (cosine_between(own.normal().into(), plane.normal().into()).abs() >= ONE_WAY && level.abs() <= tolerance).then(|| (f, own.normal()))
    };
    (0..body.face_count()).filter_map(on).collect()
}

/// Whether face `f` of `body` lies on the bar of `end`, moved in by `wall`.
fn on_bar(body: &Body, f: usize, end: &End, wall: f64) -> bool {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, f) else { return false };
    let tolerance = body.tolerance();
    (radius + wall - end.radius).abs() <= tolerance
        && cosine_between(axis.vec().into(), end.axis.into()).abs() >= ONE_WAY
        && distance_to_line(end.centre.into(), end.axis.into(), origin.into()) <= tolerance
}

/// Whether a face of `b` that is neither on one of the two bars nor one of their ends, a flat one, reaches
/// past the plane of an end, by the corners of its box; `None` where the faces have no boxes.
fn reached_by_others(b: &Body, ends: &[End; 2]) -> Option<bool> {
    let boxes = b.face_boxes()?;
    Some(boxes.iter().enumerate().any(|(f, held)| {
        let own = ends.iter().any(|e| e.faces.contains(&f) || on_bar(b, f, e, 0.0));
        !own && corners(held.min, held.max).iter().any(|c| ends.iter().any(|e| distance_along(e.centre.into(), e.axis.into(), *c) > b.tolerance()))
    }))
}

/// The eight corners of a box.
fn corners(least: Vec3, most: Vec3) -> [[f64; 3]; 8] {
    let [[x0, y0, z0], [x1, y1, z1]]: [[f64; 3]; 2] = [least.into(), most.into()];
    [[x0, y0, z0], [x1, y0, z0], [x0, y1, z0], [x1, y1, z0], [x0, y0, z1], [x1, y0, z1], [x0, y1, z1], [x1, y1, z1]]
}

/// The history of `shell`, `b` less its hollow, over `b` alone: a face of the hollow is a piece of the
/// face of `b` it was moved in from, as SMLib's shell reports it. A flat of the hollow in the plane of an
/// open end, where the other bar's wall closes a bit of the opening, is that end's inner side and no
/// piece of it, and its edges are none of the end's: as a piece its edge had the name of the opening's
/// rim, and a fillet of the rim went to it. `None` where that face is not told.
fn over_the_part(shell: &Body, b: &Body, ends: &[End; 2], wall: f64) -> Result<Option<History>> {
    let Some(cut) = shell.history() else { return Ok(None) };
    let bounds = shell.exact_bounds()?;
    let Some(centre) = point_bounds_center([bounds.min, bounds.max].map(Into::into)) else { return Ok(None) };
    let mut faces = Vec::with_capacity(cut.faces.len());
    let mut closing = BTreeSet::new();
    for (f, made) in cut.faces.iter().enumerate() {
        let of_part: Vec<FaceOrigin> = made.origins.iter().copied().filter(|o| matches!(o, FaceOrigin::Face { operand: 0, .. })).collect();
        if !of_part.is_empty() {
            faces.push(FaceProv { origins: of_part, change: made.change });
            continue;
        }
        let from: Vec<usize> = (0..b.face_count()).filter(|&g| moved_in_from(shell, f, b, g, ends, wall)).collect();
        let Some(at) = shell.closest_on_faces(&[(f, centre)])?.into_iter().next().flatten().map(|c| c.to) else { return Ok(None) };
        let asked: Vec<(usize, [f64; 3])> = from.iter().map(|&g| (g, at)).collect();
        let away = b.closest_on_faces(&asked)?;
        let nearest = from.iter().zip(away).filter_map(|(&g, c)| Some((g, c?.distance))).min_by(|a, c| a.1.total_cmp(&c.1));
        let Some((face, _)) = nearest else { return Ok(None) };
        if ends.iter().any(|e| e.faces.contains(&face)) {
            closing.insert(f);
            faces.push(record::generated(vec![FaceOrigin::Offset { operand: 0, face }]));
            continue;
        }
        faces.push(FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Split });
    }
    let edges = cut
        .edges
        .iter()
        .map(|e| {
            let mut e = e.clone();
            let closes = e.faces.iter().any(|f| closing.contains(f));
            e.origins.retain(|o| !closes && matches!(o, crate::history::EdgeOrigin::Edge { operand: 0, .. }));
            if e.origins.is_empty() {
                e.origins = record::meeting(&e.faces, &faces);
            }
            e
        })
        .collect();
    Ok(Some(History { operands: 1, faces, edges }))
}

/// Whether face `f` of `shell`, one of its hollow, can come from face `g` of `b`: a bar's side a wall
/// inside the bar, a flat a wall behind a flat, or one in the plane of an open end (where the other
/// bar's wall closes a bit of the opening).
fn moved_in_from(shell: &Body, f: usize, b: &Body, g: usize, ends: &[End; 2], wall: f64) -> bool {
    if ends.iter().any(|e| on_bar(shell, f, e, wall) && on_bar(b, g, e, 0.0)) {
        return true;
    }
    let (Some(inner), Some(outer)) = (shell.planar_face(f), b.planar_face(g)) else { return false };
    let apart = distance_along(inner.origin.into(), outer.normal().into(), outer.origin.into());
    let behind = if ends.iter().any(|e| e.faces.contains(&g)) { 0.0 } else { wall };
    cosine_between(inner.normal().into(), outer.normal().into()) <= -ONE_WAY && (apart - behind).abs() <= shell.tolerance()
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath as _;

    use super::*;
    use crate::build::{box_solid, cylinder};
    use crate::measure;

    /// Bars from the origin, each a radius and a length: the first along z, the second leaning from it
    /// by `degrees` towards x.
    fn bars(degrees: f64, [(r1, h1), (r2, h2)]: [(f64, f64); 2]) -> Body {
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let axes = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(sin, 0.0, cos)];
        let upright = cylinder(Vec3::ZERO, axes[0], r1, h1).unwrap();
        let leaning = cylinder(Vec3::ZERO, axes[1], r2, h2).unwrap();
        crate::ops::boolean(&upright, &leaning, BoolOp::Union).unwrap().unwrap()
    }

    /// A point in each of the four flat faces at the ends of [`bars`]: either side of the line the ends
    /// share, halfway to the rims.
    fn flats(degrees: f64, [(r1, h1), (r2, h2)]: [(f64, f64); 2]) -> [Vec3; 4] {
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let line = [(h2 - h1 * cos) / sin, (h1 - h2 * cos) / sin];
        let upright = |x: f64| Vec3::new(x, 0.0, h1);
        let leaning = |x: f64| Vec3::new(h2 * sin - x * cos, 0.0, h2 * cos + x * sin);
        [upright((line[0] - r1) / 2.0), upright((line[0] + r1) / 2.0), leaning((line[1] - r2) / 2.0), leaning((line[1] + r2) / 2.0)]
    }

    fn faces_at(b: &Body, points: &[Vec3]) -> Vec<usize> {
        points.iter().map(|p| b.face_within(*p, 1e-6).unwrap().unwrap()).collect()
    }

    /// The faces of `b` the history of `made`, its shell, names inner faces after. Every face is told by
    /// where it lies: a piece of a face of `b`, or of several merged, lies on one of them and faces its
    /// way. An inner one faces the other way, a wall or more from its face, or in the plane of an end of
    /// `ends`, where the other bar's wall closes a bit of the opening.
    fn sources_told(made: &Body, b: &Body, wall: f64, ends: &[usize], degrees: f64) -> BTreeSet<usize> {
        const NEAR: f64 = 1e-4;
        let history = made.history().unwrap_or_else(|| panic!("{degrees} degrees: no history"));
        assert_eq!((history.operands, history.faces.len()), (1, made.face_count()), "{degrees} degrees");
        // The point `over_the_part` chooses a source from: a wall inside two halves of a side is named after
        // the half nearest to it.
        let bounds = made.exact_bounds().unwrap();
        let middle = point_bounds_center([bounds.min, bounds.max].map(Into::into)).unwrap();
        let mut inside = BTreeSet::new();
        for (f, told) in history.faces.iter().enumerate() {
            let at = made.closest_on_faces(&[(f, middle)]).unwrap()[0].unwrap().to;
            let out = made.face_normal_at(f, at.into()).unwrap().unwrap();
            // How far face `g` of `b` is, and the cosine between its way out there and this face's.
            let from = |g: usize| {
                let c = b.closest_on_faces(&[(g, at)]).unwrap()[0].unwrap();
                (c.distance, cosine_between(b.face_normal_at(g, c.to.into()).unwrap().unwrap().into(), out.into()))
            };
            if let [FaceOrigin::Offset { operand: 0, face }] = told.origins[..] {
                let (away, way) = from(face);
                assert!(way < 0.0, "{degrees} degrees: face {f} faces the way of {face}, {way}");
                if ends.contains(&face) {
                    let end = b.planar_face(face).unwrap();
                    let level = distance_along(end.origin.into(), end.normal().into(), at);
                    assert!(level.abs() < NEAR, "{degrees} degrees: face {f} is {level} from the end {face}");
                } else {
                    assert!(away > wall - NEAR, "{degrees} degrees: face {f} is {away} from {face}");
                    inside.insert(face);
                }
                continue;
            }
            let on = |o: &FaceOrigin| match *o {
                FaceOrigin::Face { operand: 0, face } => from(face),
                _ => panic!("{degrees} degrees: {told:?}"),
            };
            let on: Vec<(f64, f64)> = told.origins.iter().map(on).collect();
            assert!(on.iter().any(|&(away, way)| away < NEAR && way > 0.99), "{degrees} degrees: face {f}, {told:?}: {on:?}");
        }
        inside
    }

    /// The issue's parts (#41434) and two others whose ends share an edge in the wall, against the
    /// volume of the joined bars less that of the inner ones, which start a wall up their axes and end
    /// where the bars do. Both are integrals over y of the area two rectangles cover (6000 steps of
    /// Simpson's rule), apart from any kernel. 15 degrees builds the ordinary way.
    #[test]
    fn bars_whose_open_ends_part_inside_the_wall_are_shelled() {
        let even = |r: f64, h: f64| [(r, h), (r, h)];
        for (degrees, sizes, wall, want) in [
            (15.0, even(13.0, 80.0), 2.0, 16523.6034),
            (15.8, even(13.0, 80.0), 2.0, 16777.9284),
            (16.0, even(13.0, 80.0), 2.0, 16846.4546),
            (17.0, even(13.0, 80.0), 2.0, 17216.7991),
            (18.0, even(13.0, 80.0), 2.0, 17613.5953),
            (18.4, even(13.0, 80.0), 2.0, 17772.8350),
            (25.0, even(10.0, 42.0), 1.5, 5360.5219),
            (40.0, even(20.0, 50.0), 2.0, 18126.5902),
        ] {
            let b = bars(degrees, sizes);
            let made = crate::offset_backend::shell(&b, &flats(degrees, sizes), wall);
            let made = made.unwrap_or_else(|e| panic!("{degrees} degrees: {e}"));
            let got = measure(&made).unwrap().volume;
            assert!((got - want).abs() < 1e-3, "{degrees} degrees: {got} against {want}");
            assert!(made.validity().is_empty(), "{degrees} degrees: {:?}", made.validity());
            assert_eq!((made.shell_count(), made.material_region_count()), (1, 1), "{degrees} degrees");
            // At 15 degrees the ordinary shell names three faces of the second bar's hollow after a face
            // they don't lie on, as pieces of it: its wall, a sliver of that and the flat that closes a
            // bit of its opening.
            if degrees < 15.5 {
                continue;
            }
            let inside = sources_told(&made, &b, wall, &faces_at(&b, &flats(degrees, sizes)), degrees);
            let sides = inside.iter().filter(|f| b.planar_face(**f).is_none()).count();
            assert!(sides >= 2 && inside.len() - sides >= 2, "{degrees} degrees: both bars' sides and bottoms, {inside:?}");
        }
    }

    /// Made by a fast run with no certified run after it, as a live preview's, they are not what OK
    /// would build: OK's certified run comes first. Certified, and where the ordinary way builds the
    /// shell, they are.
    #[test]
    fn a_preview_s_fast_shell_of_parted_bars_is_not_recorded_for_ok() {
        use crate::rigor::{Rigor, with_rigor};
        use crate::validation::{Validation, validating_recorded};
        let sizes = [(13.0, 80.0), (13.0, 80.0)];
        for (degrees, rigor, apart) in [(17.0, Rigor::Fast, true), (17.0, Rigor::Certified, false), (15.0, Rigor::Fast, false)] {
            let b = bars(degrees, sizes);
            let shelled = || with_rigor(rigor, || crate::offset_backend::shell(&b, &flats(degrees, sizes), 2.0));
            let (made, steps) = validating_recorded(Validation::Off, true, shelled);
            assert!(made.is_ok(), "{degrees} degrees, {rigor:?}: {:?}", made.err());
            assert_eq!(steps.diverged, apart, "{degrees} degrees, {rigor:?}");
        }
    }

    /// What is not told is left to the refusal: a hollow that reaches the edge or has no bar left, one
    /// of the end faces left closed, a block that reaches past an end beside the bars, and one bar with
    /// a slanted cut.
    #[test]
    fn other_ends_that_part_inside_the_wall_stay_refused() {
        let sizes = [(13.0, 80.0), (13.0, 80.0)];
        let (b, open) = (bars(17.0, sizes), flats(17.0, sizes));
        let faces = faces_at(&b, &open);
        assert_eq!(faces.iter().collect::<BTreeSet<_>>().len(), 4);
        assert!(shell(&b, &faces, 2.0).unwrap().is_some());
        assert!(shell(&b, &faces[..3], 2.0).unwrap().is_none(), "an end face left closed");
        assert!(shell(&b, &faces, 1.0).unwrap().is_none(), "the hollow reaches the edge");
        assert!(shell(&b, &faces, 13.5).unwrap().is_none(), "no bar is left inside");

        let block = box_solid(Vec3::new(-16.0, -4.0, 60.0), Vec3::new(-9.0, 4.0, 84.0)).unwrap();
        let with_block = crate::ops::boolean(&b, &block, BoolOp::Union).unwrap().unwrap();
        assert!(shell(&with_block, &faces_at(&with_block, &open), 2.0).unwrap().is_none(), "a block past an end");

        // One bar of radius 10 and length 30, cut by the plane through (9, 0, 30) that leans 30 degrees
        // from its axis: the edge between the two flats is 1 inside the rim.
        let bar = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 10.0, 30.0).unwrap();
        let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
        let slanted = Plane { origin: Vec3::new(9.0, 0.0, 30.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(-sin, 0.0, cos) };
        let past = cylinder(slanted.origin, slanted.normal(), 200.0, 200.0).unwrap();
        let cut = crate::ops::boolean(&bar, &past, BoolOp::Cut).unwrap().unwrap();
        let open = [Vec3::new(-5.0, 0.0, 30.0), Vec3::new(9.6, 0.0, 30.0 - 0.6 * cos / sin)];
        let e = crate::offset_backend::shell(&cut, &open, 2.0).unwrap_err().to_string();
        assert!(e.contains("no longer meet at their corner"), "{e}");
    }

    /// Only a part whose other faces are all flat is taken (#43343's review): with a hole across the bars,
    /// or on a round plate, the shell is refused after the longer bars' too, and the wait for that was all
    /// this added. Bars turned in space and a bar whose side is split in halves are taken.
    #[test]
    fn bars_with_another_curved_face_are_declined_at_once() {
        let sizes = [(13.0, 80.0), (13.0, 80.0)];
        let (b, open) = (bars(17.0, sizes), flats(17.0, sizes));
        let taken = |b: &Body, open: &[Vec3]| ends(b, &faces_at(b, open)).unwrap().is_some();
        assert!(taken(&b, &open), "the bars alone");

        let across = cylinder(Vec3::new(5.0, -40.0, 40.0), Vec3::new(0.0, 1.0, 0.0), 3.0, 80.0).unwrap();
        let with_hole = crate::ops::boolean(&b, &across, BoolOp::Cut).unwrap().unwrap();
        assert!(!taken(&with_hole, &open), "a hole across the bars");
        let plate = cylinder(Vec3::new(0.0, 0.0, -10.0), Vec3::new(0.0, 0.0, 1.0), 30.0, 10.0).unwrap();
        let on_plate = crate::ops::boolean(&b, &plate, BoolOp::Union).unwrap().unwrap();
        assert!(!taken(&on_plate, &open), "bars on a round plate");

        // The first bar along `up`, the second leaning towards `across`, both unit and square to each other.
        let (up, across) = (Vec3::new(0.36, 0.48, 0.8), Vec3::new(0.8, -0.6, 0.0));
        let (sin, cos) = 17.0_f64.to_radians().det_sin_cos();
        let upright = cylinder(Vec3::ZERO, up, 13.0, 80.0).unwrap();
        let leaning = cylinder(Vec3::ZERO, across * sin + up * cos, 13.0, 80.0).unwrap();
        let turned = crate::ops::boolean(&upright, &leaning, BoolOp::Union).unwrap().unwrap();
        assert!(taken(&turned, &open.map(|p| across * p.x + up * p.z)), "bars turned in space");

        // A plane through the first bar's axis halves its side.
        let middle = Plane { origin: Vec3::ZERO, x: Vec3::new(0.8, 0.6, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let side = faces_at(&b, &[Vec3::new(-13.0, 0.0, 40.0)]);
        let halves = crate::splitface::split_faces(&b, &side, &crate::SplitTool::Plane(middle)).unwrap();
        assert!(halves.face_count() > b.face_count(), "{} faces of {}", halves.face_count(), b.face_count());
        assert!(taken(&halves, &open), "a side in halves");
    }

    /// A flat notch in the first bar's side, 2 deep and from 5 to 25 up, is no reason to decline. By hand the
    /// part loses a segment of the disc of radius 13 past 11, 20 high, and the hollow one of the disc of
    /// radius 11 past 9, 24 high; what the second bar has there lies in the first.
    #[test]
    fn bars_with_a_flat_notch_are_shelled() {
        let sizes = [(13.0, 80.0), (13.0, 80.0)];
        let block = box_solid(Vec3::new(-20.0, -20.0, 5.0), Vec3::new(-11.0, 20.0, 25.0)).unwrap();
        let b = crate::ops::boolean(&bars(17.0, sizes), &block, BoolOp::Cut).unwrap().unwrap();
        let made = crate::offset_backend::shell(&b, &flats(17.0, sizes), 2.0).unwrap();
        let segment = |r: f64, x: f64| r * r * (x / r).det_acos() - x * (r * r - x * x).sqrt();
        let want = 17216.7991 - 20.0 * segment(13.0, 11.0) + 24.0 * segment(11.0, 9.0);
        let got = measure(&made).unwrap().volume;
        assert!((got - want).abs() < 1e-3, "{got} against {want}");
        assert!(made.validity().is_empty(), "{:?}", made.validity());
    }

    /// The shell of the longer bars says nothing of thinner walls, for nobody sees it. The user's own does:
    /// on a round plate these bars are refused at 2 mm and build at 0.5.
    #[test]
    fn only_the_shell_asked_for_tries_thinner_walls() {
        let sizes = [(13.0, 80.0), (13.0, 80.0)];
        let plate = cylinder(Vec3::new(0.0, 0.0, -10.0), Vec3::new(0.0, 0.0, 1.0), 30.0, 10.0).unwrap();
        let b = crate::ops::boolean(&bars(17.0, sizes), &plate, BoolOp::Union).unwrap().unwrap();
        let refusal = |thinner| shell_and_thinner(&b, &flats(17.0, sizes), 2.0, thinner).unwrap_err().to_string();
        let (tried, left) = (refusal(ThinnerWalls::Tried), refusal(ThinnerWalls::Left));
        assert!(tried.contains("a wall of 0.5 mm builds"), "{tried}");
        assert!(!left.contains("builds"), "{left}");
    }
}
