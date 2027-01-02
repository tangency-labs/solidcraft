use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{IDENTITY, Mat, apply_point, mat_mul};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom as _, Vec3Geom as _};
use solidcraft_kernel::api::record::Vec3;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::{ContactDepth, ContactGeometry, ContactHits, DECIDED, GapWork, MEASURED, Member, MemberKey, member_pair};
use crate::{Result, Session};

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap()
}
fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}
fn slider() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    s
}
/// #42845: a box that stands still 5 m away asks a turn of the bar for no more samples.
#[test]
fn a_still_body_far_away_does_not_slow_a_drag() {
    let mut s = Session::default();
    for (name, corner, size) in
        [("Base", [-150, -150, -5], [300, 300, 5]), ("Bar", [-5, -5, 0], [70, 10, 8]), ("Far", [5000, 5000, 5000], [10, 10, 10])]
    {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "new"}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    let at = json!({"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base:1", "b": "Bar:1", "at": at, "name": "Hinge"}));
    run(&mut s, "contact.enable_all", json!({}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    let reply = run(&mut s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 4], "point": [32.5, 56.291651, 4]}));
    assert!(reply.get("stopped_by_budget").is_none_or(Value::is_null), "{reply}");
    assert!(reply["error_mm"].as_f64().unwrap() < 1e-3, "{reply}");
}

#[test]
fn contact_depth_reads_the_solids_instead_of_their_meshes() {
    let s = slider();
    let mut geometry = ContactGeometry::new(&s).unwrap();
    let moving = occurrence(&s, "B");
    assert_eq!(geometry.bodies.len(), 2);
    // The depth search refines to one eighth of the contact tolerance.
    let precision = geometry.bodies.iter().map(|body| body.size).fold(1.0, f64::max) * 1e-4 / 8.0;
    for cached in &mut geometry.bodies {
        assert_eq!(cached.body.face_count(), 6);
        assert_eq!(cached.body.edge_count(), 12);
        assert_eq!(cached.body.vertex_count(), 8);
        assert_eq!(cached.body.shell_count(), 1);
        cached.mesh = std::sync::Arc::new(Mesh::default());
    }

    // Two 10 mm cubes. The 2 mm offsets across the slide leave room for a point on the
    // advancing face to lie 2 mm inside the other cube when the planes are 2 mm apart.
    // The rotation takes the same pair out of alignment with the world axes.
    for (origin, (sin, cos)) in [(0.0, (0.0, 1.0)), (0.0, 0.6_f64.det_sin_cos()), (1e12, (0.0, 1.0))] {
        let a = [[cos, sin, 0.0, 0.0], [-sin, cos, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [origin, origin, origin, 1.0]];
        for (x, expected) in [(11.0, None), (10.0, None), (8.0, Some(2.0))] {
            let mut b = a;
            let shift = apply_point(&a, Vec3::new(x - 20.0, 2.0, 2.0));
            b[3] = [shift.x, shift.y, shift.z, 1.0];
            let frames: Vec<_> = geometry.bodies.iter().map(|body| if body.path == [moving] { b } else { a }).collect();
            let depth = geometry.depth(0, &frames, &mut 0, usize::MAX, None).unwrap_or_else(|error| panic!("{origin}, {sin}, {x}: {error}"));
            if let Some(expected) = expected {
                assert!(depth.lower >= expected - precision && depth.lower <= expected + 1e-8, "{origin}, {sin}, {x}: {depth:?}");
                assert!(expected <= depth.upper && depth.upper <= expected + precision, "{origin}, {sin}, {x}: {depth:?}");
            } else {
                assert!(depth.upper <= depth.tolerance, "{x}: {depth:?}");
                if origin == 0.0 && sin == 0.0 && x > 10.0 {
                    assert_eq!(depth.upper, 0.0, "the cube boxes are separated: {depth:?}");
                }
            }
        }
    }
}

/// The closed outline through these points, extruded 10 mm from z = 0 and shelled 1 mm: its
/// offset faces carry a procedural definition, which has no depth enclosure.
fn spline_shell(s: &mut Session) {
    part(
        s,
        "Shell",
        &[
            ("sketch.create", json!({"plane": "XY", "name": "Outline"})),
            (
                "sketch.spline.fit_point",
                json!({"periodic": true, "points": [[125, 20], [112.9, 27.57], [75, 29], [37.1, 27.57], [25, 20], [42.1, 13.43], [75, 9], [107.9, 13.43]]}),
            ),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Outline", "distance": 10, "operation": "new", "body_name": "Wall"})),
            ("solid.shell", json!({"faces": [], "thickness": 1, "body": "Wall"})),
        ],
    );
}

fn post_and_spline_shell_on_a_plate() -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([0.0, 0.0, 0.0], [100.0, 40.0, 10.0], "new")]);
    part(&mut s, "Post", &[block([10.0, 10.0, 5.0], [20.0, 20.0, 25.0], "new")]);
    spline_shell(&mut s);
    s
}

/// The 150 x 40 plate (its top at z = 0) `extra` bodies of the part `Plate`, [`spline_shell`]
/// resting on it, and a slider named `Rail` moving the shell along `axis`.
fn spline_shell_on_a_plate(axis: [f64; 3], extra: &[(&'static str, Value)]) -> Session {
    let mut s = Session::default();
    let plate = [block([0.0, 0.0, -10.0], [150.0, 40.0, 0.0], "new")];
    part(&mut s, "Plate", &plate.iter().chain(extra).cloned().collect::<Vec<_>>());
    spline_shell(&mut s);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": axis});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Shell", "at": at, "name": "Rail"}));
    s
}

/// [`spline_shell_on_a_plate`] along x, with a 4 x 2.5 x 6 peg in the shell's box beyond each tip:
/// the left one a body of the plate the shell rests on, so that pair touches at the start with
/// their boxes overlapping, the right one a part `Right`. The outline runs through its tips
/// (25, 20) and (125, 20) and along its lower side through (42.1, 13.43), (75, 9) and
/// (107.9, 13.43), so the pegs (y 9.5 to 12, x 26 to 30 and 120 to 124, z 2 to 8) stand below it
/// and 2 mm above the plate. Between (42.1, 13.43) and (75, 9) the outline passes y = 11, inside
/// the pegs' height, so driven 45 mm down the left peg (its face at x = 30) has been met; likewise
/// the right one (at x = 120) driven 45 mm up.
fn spline_shell_between_pegs() -> Session {
    let mut s = spline_shell_on_a_plate([1.0, 0.0, 0.0], &[block([26.0, 9.5, 2.0], [30.0, 12.0, 8.0], "new")]);
    part(&mut s, "Right", &[block([120.0, 9.5, 2.0], [124.0, 12.0, 8.0], "new")]);
    s
}

/// Whether a stop is between the parts named `a` and `b` (`Name:1`).
fn stopped_by(by: &Value, a: &str, b: &str) -> bool {
    let names = [by["a"].as_str(), by["b"].as_str()];
    let named = |n: &str| names.iter().any(|x| x.is_some_and(|x| x.split(':').next() == Some(n)));
    named(a) && named(b)
}

/// Clear of the pegs in its box, the shell makes pairs the depth bracket cannot decide (its offset
/// faces); their exact shared volume says clear.
#[test]
fn a_spline_shell_clear_of_parts_in_its_box_checks_clear() {
    let mut s = spline_shell_between_pegs();
    run(&mut s, "motion.study", json!({"name": "Nudge", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 0], [2, 1]]}]}));
    let r = run(&mut s, "motion.interference", json!({"study": "Nudge", "occurrences": ["Shell"], "against": ["Plate", "Right"]}));
    assert_eq!(r["collisions"], json!([]), "{r}");
    assert_eq!((&r["clear"], &r["truncated"]), (&json!(true), &json!(false)), "{r}");
}

/// The shell slides on the plate it rests on, whose peg in the shell's box leaves their depth
/// undecided at every sample: 1 mm up (as far as the interference study above) stays clear, and
/// on up it stops at the right peg, never at the plate.
#[test]
fn a_spline_shell_resting_on_a_plate_sweeps_to_a_peg() {
    let mut s = spline_shell_between_pegs();
    let clear = run(&mut s, "joint.sweep", json!({"joint": "Rail", "from": 0, "to": 1, "step": 0.5}));
    assert_eq!(clear["touching_at_start"].as_array().map(Vec::len), Some(1), "{clear}");
    assert!(clear["stopped_by"].is_null(), "{clear}");
    let met = run(&mut s, "joint.sweep", json!({"joint": "Rail", "from": 0, "to": 50, "step": 1}));
    assert!(stopped_by(&met["stopped_by"], "Shell", "Right"), "{met}");
    let at = met["stopped_at"].as_f64().unwrap_or(f64::NAN);
    assert!(at > 0.0 && at < 45.0, "{met}");
}

/// Pushed down into the plate it rests on, the shell stops where it stands: it shares volume with
/// the plate as soon as it goes down.
#[test]
fn a_spline_shell_pushed_into_the_plate_it_rests_on_stops_at_once() {
    let mut s = spline_shell_on_a_plate([0.0, 0.0, 1.0], &[]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Rail", "from": 0, "to": -1, "step": 0.25, "refine": 0.001}));
    assert!(stopped_by(&r["stopped_by"], "Shell", "Plate"), "{r}");
    let at = r["stopped_at"].as_f64().unwrap_or(f64::NAN);
    assert!((-0.0011..=0.0).contains(&at), "{r}");
}

/// Both ways along the plate it rests on, the shell's limits are the pegs: the plate's own on the
/// left, the part `Right` on the right.
#[test]
fn find_limits_of_a_spline_shell_resting_on_a_plate_are_its_pegs() {
    let mut s = spline_shell_between_pegs();
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Rail", "step": 1}));
    let v = &r["values"][0];
    let (min, max) = (v["min"].as_f64().unwrap_or(f64::NAN), v["max"].as_f64().unwrap_or(f64::NAN));
    assert!(stopped_by(&v["min_by"], "Shell", "Plate") && min > -45.0 && min < 0.0, "{r}");
    assert!(stopped_by(&v["max_by"], "Shell", "Right") && max > 0.0 && max < 45.0, "{r}");
}

#[test]
fn an_unenclosed_spline_shell_is_decided_by_its_shared_volume() {
    use solidcraft_kernel::api::record::brep::{Surface, blend::BlendDefinition};

    let s = post_and_spline_shell_on_a_plate();
    let base = occurrence(&s, "Base");
    let post = occurrence(&s, "Post");
    let shell = occurrence(&s, "Shell");
    let mut geometry = ContactGeometry::of_sets(&s, &[vec![base, post], vec![base, shell]]).unwrap();
    geometry.pairs.sort_by_key(|(_, _, a, b)| a.0 == MemberKey::Occurrence(shell) || b.0 == MemberKey::Occurrence(shell));
    assert_eq!(geometry.pairs.len(), 2);
    let shell_body = &geometry.bodies.iter().find(|body| body.path == [shell]).unwrap().body;
    assert_eq!(shell_body.shell_count(), 2);
    assert!(
        solidcraft_kernel::query::Query::of(shell_body)
            .record()
            .faces
            .iter()
            .any(|face| { matches!(&face.surface, Surface::Blend { definition } if matches!(definition.as_ref(), BlendDefinition::Offset(_))) })
    );

    let (hits, complete) = geometry.hits(&s, &mut 0, usize::MAX, true).unwrap();
    assert!(complete, "{hits:?}");
    let depth = |other: u64| {
        let pair = member_pair(&MemberKey::Occurrence(base), &MemberKey::Occurrence(other));
        hits.iter().find(|(a, b, _)| member_pair(&a.0, &b.0) == pair).map(|h| h.2)
    };
    assert_eq!(hits.len(), 2, "{hits:?}");
    // The bottom of the post lies halfway through the 10 mm plate. A point at
    // its centre attains 5 mm of clearance, the most any point in the plate can reach.
    assert!(depth(post).is_some_and(|d| (4.998..=5.0).contains(&d)), "{hits:?}");
    // The shell's wall stands in the plate (z 0 to 10, x 25 to 100 of the outline): no depth is
    // certified for its offset faces, and its shared volume finds it.
    assert_eq!(depth(shell), Some(0.0), "{hits:?}");
}

#[test]
fn a_truncated_study_counts_the_sample_its_shared_volume_decided() {
    use super::super::analysis::{checked_pairs, interference_within};

    let mut s = post_and_spline_shell_on_a_plate();
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Shell", "at": at, "name": "Rail"}));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 0], [2, 1]]}]}));
    let p = json!({"study": "Push", "occurrences": ["Post", "Shell"], "against": ["Base"]});
    let geometry = checked_pairs(&s, &p, "motion.interference").unwrap();
    let mut work = geometry.placement_work();
    let (hits, complete) = geometry.hits(&s, &mut work, usize::MAX, true).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(complete);

    // Exactly enough work for the first sample, so the next one is never checked.
    let result = interference_within(&mut s, &p, work, None).unwrap();
    assert_eq!(result["truncated"], true, "{result}");
    assert_eq!(result["samples"], 1, "{result}");
    assert_eq!(result["collisions"].as_array().unwrap().len(), 2, "{result}");
    assert_eq!(result["checked_to"], json!(0.0), "{result}");
}

#[test]
fn contact_depth_of_contained_spheres_uses_their_radii() {
    let s = slider();
    let mut geometry = ContactGeometry::new(&s).unwrap();
    for (cached, radius) in geometry.bodies.iter_mut().zip([10.0, 9.0]) {
        cached.body = solidcraft_kernel::sphere(Vec3::ZERO, radius).unwrap();
        cached.exact_box = cached.body.exact_bounds().unwrap();
        cached.size = cached.body.size();
        cached.mesh = std::sync::Arc::new(Mesh::default());
        assert_eq!(cached.body.face_count(), 1);
        assert_eq!(cached.body.edge_count(), 1);
        assert_eq!(cached.body.vertex_count(), 2);
        assert_eq!(cached.body.shell_count(), 1);
    }
    // Along the line of centres the inner sphere is 8.5 mm from the outer
    // centre at its nearest point, hence 1.5 mm inside. Concentric spheres
    // reach 1 mm everywhere on the inner sphere.
    for (offset, expected) in [(0.0, Some(1.0)), (0.5, Some(1.5)), (19.0, None)] {
        let a = solidcraft_doc::IDENTITY;
        let mut b = a;
        b[3][0] = offset;
        let frames = [a, b];
        let depth = geometry.depth(0, &frames, &mut 0, usize::MAX, None).unwrap();
        if let Some(expected) = expected {
            assert!((depth.lower - expected).abs() < 1e-8 && depth.upper >= expected, "{offset}: {depth:?}");
            assert!(depth.upper <= depth.lower + depth.tolerance / 8.0, "{offset}: {depth:?}");
        } else {
            assert!(depth.upper <= depth.tolerance, "{offset}: {depth:?}");
        }
    }
}

#[test]
fn contact_depth_refuses_an_overflowing_placement() {
    let s = slider();
    let geometry = ContactGeometry::new(&s).unwrap();
    let a = solidcraft_doc::IDENTITY;
    let mut b = a;
    b[0][0] = f64::MAX;
    let frames = [a, b];
    let error = geometry.depth(0, &frames, &mut 0, usize::MAX, None).unwrap_err();
    assert_eq!(error.to_string(), "the operation failed: measure: invalid argument");
}

#[test]
fn contact_depth_at_the_threshold_falls_back_to_the_shared_volume() {
    let s = slider();
    let mut geometry = ContactGeometry::new(&s).unwrap();
    let frames = geometry.frames(&s).unwrap();
    assert_eq!(frames.len(), 2);
    // The overlap is exactly 0.125 mm. Choose the cached size that gives the
    // motion check this same threshold so the analytic bracket can straddle it.
    for ((cached, frame), x) in geometry.bodies.iter_mut().zip(frames).zip([0.0, 1.875]) {
        let local = solidcraft_doc::mat_inverse(&frame).unwrap();
        let centre = apply_point(&local, Vec3::new(x, 0.0, 0.0));
        cached.body = solidcraft_kernel::sphere(centre, 1.0).unwrap();
        cached.exact_box = cached.body.exact_bounds().unwrap();
        cached.size = 1250.0;
    }
    // The spheres share a lens 0.125 mm deep: the bracket at that tolerance does not decide,
    // and their exact shared volume finds them passing into each other.
    let (hits, complete) = geometry.hits(&s, &mut 0, usize::MAX, true).unwrap();
    assert!(complete, "{hits:?}");
    let [(_, _, depth)] = hits.as_slice() else { panic!("expected one hit: {hits:?}") };
    assert!((0.0..=0.125 + 1e-9).contains(depth), "{hits:?}");
}

// ---- Interference: a short depth search first ----

/// The plate with two holes of #45062 and a paddle with two of its own, `gap` below it, on a hinge at
/// the end of the plate; contact sets are off, so a drive goes where it is told.
fn holed_paddle_under_a_holed_cover(gap: f64) -> Session {
    let mut s = Session::default();
    let hole =
        |x: f64, y: f64, z: f64| ("solid.cylinder", json!({"base": [x, y, z], "axis": [0, 1, 0], "radius": 1.5, "height": 5, "operation": "cut"}));
    let top = -gap;
    part(&mut s, "Cover", &[block([5.0, 0.0, 0.0], [65.0, 3.0, 30.0], "new"), hole(33.0, -1.0, 8.0), hole(33.0, -1.0, 22.0)]);
    let paddle = [block([-3.0, top - 3.0, 0.0], [65.0, top, 30.0], "new"), hole(33.4, top - 4.0, 8.0), hole(33.4, top - 4.0, 22.0)];
    part(&mut s, "Paddle", &paddle);
    let at = json!({"occurrence": 0, "point": [0, top - 1.5, 0], "z": [0, 0, -1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Paddle", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Cover", "Paddle"]}));
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    s
}

/// #45062: a paddle turned off the cover it rested on, or lay just under, shares no volume with it, and
/// is found clear without halving the faces until their depth is enclosed. Standing still, it costs no
/// search at all.
#[test]
fn a_paddle_turned_off_its_cover_is_found_clear_with_a_short_search() {
    use crate::cmd::motion::contact_sweep::counts;

    for gap in [0.0, 0.01] {
        let mut s = holed_paddle_under_a_holed_cover(gap);
        let g = ContactGeometry::of_sets(&s, &[vec![occurrence(&s, "Cover"), occurrence(&s, "Paddle")]]).unwrap();
        for degrees in [0.5, 1.0, 3.0, 8.0, 17.0] {
            drive(&mut s, json!(degrees));
            counts::take_depth_work();
            let mut work = 0;
            let (hits, complete) = g.hits(&s, &mut work, usize::MAX, true).unwrap();
            assert!(hits.is_empty() && complete, "{gap}, {degrees}: {hits:?}");
            let searched = counts::take_depth_work();
            assert!(searched > 0 && searched <= super::QUICK_DEPTH_WORK + 1, "{gap}, {degrees}: searched {searched}");
            let mut again = 0;
            assert!(g.hits(&s, &mut again, usize::MAX, true).unwrap().0.is_empty());
            assert_eq!((again, counts::take_depth_work()), (work, 0), "{gap}, {degrees}: a still pair");
        }
    }
}

/// A paddle passing into its cover is intersected with it once at each position: the volume asked after the
/// short search is the one reported. The answers do not depend on the order the positions are asked in.
#[test]
fn a_paddle_in_its_cover_is_intersected_once_at_each_position() {
    use crate::cmd::motion::contact_sweep::counts;

    let mut s = holed_paddle_under_a_holed_cover(0.0);
    let (cover, paddle) = (occurrence(&s, "Cover"), occurrence(&s, "Paddle"));
    let (a, b) = (MemberKey::Occurrence(cover), MemberKey::Occurrence(paddle));
    let g = ContactGeometry::of_sets(&s, &[vec![cover, paddle]]).unwrap();
    let mut asked = |g: &ContactGeometry, degrees: f64| {
        drive(&mut s, json!(degrees));
        counts::take_intersected();
        let mut work = 0;
        let hits = hit_bits(g.hits(&s, &mut work, usize::MAX, true)).unwrap();
        let mut booleans = 8;
        let volume = g.shared_volume(&s.doc, &a, &b, &mut booleans, 8).unwrap();
        ((hits, work, volume.to_bits(), booleans), counts::take_intersected())
    };
    let positions = [-0.5, -0.3, 0.0, 0.5, 8.0];
    let alone = positions.map(|at| uncached(&g, |fresh| asked(fresh, at)));
    for (at, (answer, intersected)) in positions.iter().zip(&alone) {
        assert_eq!((answer.0.0.len(), *intersected), (usize::from(*at < 0.0), 1), "{at}");
    }
    for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [3, 0, 4, 1, 2]] {
        for i in order {
            assert_eq!(asked(&g, positions[i]).0, alone[i].0, "{order:?}, {}", positions[i]);
        }
    }
    // Asked again where it stands, a pair takes as much of the volumes a position may ask for.
    for at in [-0.3, 0.5] {
        drive(&mut s, json!(at));
        let frames = g.frames(&s).unwrap();
        for left in [2, 1, 0] {
            let of = |g: &ContactGeometry| {
                let (mut work, mut booleans) = (0, left);
                let depth = g.depth_unless_clear(0, &s.doc, &frames, &mut work, usize::MAX, &mut booleans).unwrap();
                (depth.map(|d| (d.lower.to_bits(), d.upper.to_bits())), work, booleans)
            };
            let first = uncached(&g, of);
            assert_eq!((of(&g), of(&g)), (first, first), "{at}, {left} left");
        }
    }
}

/// A clear pair is searched in full where the volumes a position may ask for have run out. Back at that
/// place with volumes left, it counts the short search alone, as if it had never been there.
#[test]
fn a_clear_pair_back_where_it_was_searched_in_full_counts_the_short_search() {
    let mut s = holed_paddle_under_a_holed_cover(0.0);
    let g = ContactGeometry::of_sets(&s, &[vec![occurrence(&s, "Cover"), occurrence(&s, "Paddle")]]).unwrap();
    let mut asked = |g: &ContactGeometry, degrees: f64, mut left: usize| {
        drive(&mut s, json!(degrees));
        let mut work = 0;
        let depth = g.depth_unless_clear(0, &s.doc, &g.frames(&s).unwrap(), &mut work, usize::MAX, &mut left).unwrap();
        (depth.map(|d| (d.lower.to_bits(), d.upper.to_bits())), work)
    };
    let alone = uncached(&g, |fresh| asked(fresh, 0.5, 1));
    assert_eq!(alone, (None, super::QUICK_DEPTH_WORK));
    let (_, in_full) = asked(&g, 0.5, 0);
    assert!(in_full > super::QUICK_DEPTH_WORK, "{in_full}");
    assert_eq!(asked(&g, 8.0, 1).0, None);
    assert_eq!(asked(&g, 0.5, 1), alone);
}

/// The hits of `g` in `s` with every pair searched in full, and what that costs.
fn hits_searched_in_full(g: &ContactGeometry, s: &Session) -> (Vec<Hit>, bool) {
    let frames = g.frames(s).unwrap();
    let (mut out, mut complete, mut booleans) = (Vec::new(), true, super::MAX_INTERSECTIONS);
    for (i, (_, _, a, b)) in g.pairs.iter().enumerate() {
        let depth = g.depth(i, &frames, &mut 0, usize::MAX, None).unwrap();
        let hit = if depth.lower > depth.tolerance {
            true
        } else if depth.upper <= depth.tolerance {
            false
        } else {
            let volume = g.pair_volume(i, &s.doc, &mut booleans).ok().filter(|v| v.is_finite());
            complete &= volume.is_some();
            volume.is_some_and(|v| v > 0.0)
        };
        if hit {
            out.push((Member::clone(a), Member::clone(b), depth.lower.to_bits()));
        }
    }
    (out, complete)
}

/// A block resting on a plate beside its wall, a hair off it, a sliver into it or well into it, flat or
/// turned; a rod lying on the plate along a line and a ball over the rim of its hole: each is found
/// passing into the plate, or not, as a full search finds it, with the same depth to the bit.
#[test]
fn a_short_depth_search_finds_what_a_full_one_does() {
    // The plate's top is at z = 0, the wall's face at x = 40.
    let plate = [
        block([0.0, 0.0, -10.0], [50.0, 40.0, 0.0], "new"),
        block([40.0, 0.0, 0.0], [50.0, 40.0, 10.0], "join"),
        ("solid.cylinder", json!({"base": [20, 20, -11], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "cut"})),
    ];
    let resting = |z: f64| block([10.0, 10.0, z], [30.0, 30.0, z + 5.0], "new");
    let rod = ("solid.cylinder", json!({"base": [10, 30, 4], "axis": [1, 0, 0], "radius": 4, "height": 20, "operation": "new"}));
    // Its centre is 4 above a hole of radius 3.
    let ball = ("solid.sphere", json!({"center": [20, 20, 4], "radius": 5, "operation": "new"}));
    // The moving part, the angles it is turned to, and how many of them have it in the plate; one
    // of them shares less than the contact tolerance of depth (1e-4 of the plate's size).
    let cases = [
        (resting(1e-5), vec![0.0, -0.3], 0),
        (resting(0.0), vec![0.0, -0.3, 0.3], 1),
        (resting(-0.02), vec![0.0], 1),
        (resting(-1e-3), vec![0.0], 1),
        (rod, vec![0.0], 0),
        (ball, vec![0.0], 0),
    ];
    for (k, (moving, angles, want)) in cases.into_iter().enumerate() {
        let mut s = Session::default();
        part(&mut s, "Plate", &plate);
        part(&mut s, "Part", &[moving]);
        // Turned to an angle below 0, the block lifts off the plate about its edge at x = 10.
        let at = json!({"occurrence": 0, "point": [10, 20, 0], "z": [0, 1, 0]});
        run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Part", "at": at, "name": "Joint"}));
        run(&mut s, "contact.create", json!({"occurrences": ["Plate", "Part"]}));
        run(&mut s, "contact.enable_sets", json!({"enabled": false}));
        let g = ContactGeometry::of_sets(&s, &[vec![occurrence(&s, "Plate"), occurrence(&s, "Part")]]).unwrap();
        let mut found = 0;
        for degrees in angles {
            drive(&mut s, json!(degrees));
            let short = hit_bits(g.hits(&s, &mut 0, usize::MAX, true)).unwrap();
            let full = uncached(&g, |fresh| hits_searched_in_full(fresh, &s));
            assert_eq!(short, full, "case {k} at {degrees}");
            found += short.0.len();
        }
        assert_eq!(found, want, "case {k}");
    }
}

/// Carried 10,000 km off together, the paddle and its cover can't be intersected: a pair the short search
/// leaves open is then searched in full, whether the paddle is clear of the cover or in it.
#[test]
fn a_pair_whose_intersection_fails_is_searched_in_full() {
    let mut s = holed_paddle_under_a_holed_cover(0.0);
    for (degrees, want) in [(8.0, 0), (-0.3, 1)] {
        drive(&mut s, json!(degrees));
        let near = s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>();
        for occurrence in &mut s.doc_mut().occurrences {
            occurrence.transform[3][0] += 1e10;
        }
        let g = ContactGeometry::of_sets(&s, &[vec![occurrence(&s, "Cover"), occurrence(&s, "Paddle")]]).unwrap();
        assert!(g.pair_volume(0, &s.doc, &mut 1).is_err(), "{degrees}: the intersection fails there");
        let (mut work, mut full_work) = (0, 0);
        let short = hit_bits(g.hits(&s, &mut work, usize::MAX, true)).unwrap();
        let full = uncached(&g, |fresh| {
            fresh.depth(0, &fresh.frames(&s).unwrap(), &mut full_work, usize::MAX, None).unwrap();
            hits_searched_in_full(fresh, &s)
        });
        assert_eq!(short, full, "{degrees}");
        assert_eq!((short.0.len(), work), (want, full_work), "{degrees}");
        assert!(work > super::QUICK_DEPTH_WORK, "{degrees}: {work}");
        for (occurrence, transform) in s.doc_mut().occurrences.iter_mut().zip(near) {
            occurrence.transform = transform;
        }
    }
}

fn rail_value(s: &Session) -> f64 {
    s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().values[0]
}

#[test]
fn joint_pose_contact_reuses_reference_geometry_across_new_placements() {
    let mut s = slider();
    // Measure the swept-contact geometry factory, separately from other joint work.
    super::ContactGeometry::new(&s).unwrap();
    for value in [11., 12., 13., 14.] {
        let result = run(&mut s, "joint.drive", json!({"joint":"Rail","value":value}));
        let (_, work) = crate::kernel::profile::capture(|| super::ContactGeometry::new(&s).unwrap());
        assert!(result["stopped_by_contact"].is_null(), "{result}");
        assert!((rail_value(&s) - value).abs() < 1e-8);
        assert_eq!(work.tessellate_ms, 0., "unchanged contact bodies were tessellated for slider value {value}");
    }
    // Reusing geometry must still stop a genuine collision, including an endpoint beyond it.
    let result = run(&mut s, "joint.drive", json!({"joint":"Rail","value":-30}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    assert!(rail_value(&s).abs() < 2e-3);
}

#[test]
fn slider_cannot_tunnel_to_a_collision_free_endpoint() {
    let mut s = slider();
    let result = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -30}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    assert!(rail_value(&s).abs() < 2e-3, "{}", rail_value(&s));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!((rail_value(&s) - 10.0).abs() < 1e-6, "can move away from contact");
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -100000}));
    assert!((rail_value(&s) + 100000.0).abs() < 1e-6, "disabled contact skips sweep budget");
}

/// Each drive with contact on meshed every body in a contact set again: a body that did not
/// change keeps its contact mesh across drives (and scratch copies), a changed one is meshed anew.
#[test]
fn contact_meshes_are_made_once_per_body() {
    let mut s = slider();
    let meshes = |s: &Session| super::ContactGeometry::new(s).unwrap().bodies.iter().map(|b| b.mesh.clone()).collect::<Vec<_>>();
    let first = meshes(&s);
    assert_eq!(first.len(), 2);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 5}));
    let scratch = s.scratch();
    for again in [meshes(&s), meshes(&scratch)] {
        assert!(first.iter().zip(&again).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)), "the same meshes, not tessellated again");
    }
    // A body that changed is meshed for what it is now.
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [24, 4, 10], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let changed = meshes(&s);
    assert!(changed.iter().zip(&first).any(|(a, b)| !std::sync::Arc::ptr_eq(a, b)));
    assert!(changed.iter().map(|m| m.bounds().max.z).fold(0.0, f64::max) > 11.0, "the joined box is in the contact mesh");
}

/// A body's exact box is kept with its contact mesh across drives: made again from what was kept, each
/// body's box is its solid's own, to the bit; a part moved keeps its box, and a part that grew between
/// two drives is boxed as it is now, and a block slid toward it stops on it.
#[test]
fn a_kept_exact_box_is_the_bodys_own_and_follows_a_change() {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0], "new")]);
    part(&mut s, "Block", &[block([20.0, 0.0, 0.0], [30.0, 10.0, 10.0], "new")]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Base", "Block");
    let bits = |b: &Aabb3| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits);
    let boxes = |s: &Session| -> Vec<[u64; 6]> {
        let g = super::ContactGeometry::new(s).unwrap();
        for b in &g.bodies {
            assert_eq!(bits(&b.exact_box), bits(&b.body.exact_bounds().unwrap()), "{}", b.name);
        }
        g.bodies.iter().map(|b| bits(&b.exact_box)).collect()
    };
    let first = boxes(&s);
    let (value, stopped) = drive(&mut s, json!(-30));
    assert!(stopped && (value + 10.0).abs() < 2e-3, "{value}");
    assert_eq!(boxes(&s), first, "moved, not changed");
    assert!(!drive(&mut s, json!(0)).1);
    run(&mut s, "component.activate", json!({"component": "Base"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 10, "height": 10, "corner": [10, 0, 0], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let grown = boxes(&s);
    assert!(grown.iter().any(|b| (f64::from_bits(b[3]) - 14.0).abs() < 1e-6) && grown != first, "{grown:?}");
    let (value, stopped) = drive(&mut s, json!(-30));
    assert!(stopped && (value + 6.0).abs() < 2e-3, "stopped on the grown part: {value}");
}

/// A linkage of four parts in one contact set: making its contact geometry reads each occurrence of
/// the design once to find the parts placed in each component, not once for each placement the walk
/// down the design passes.
#[test]
fn contact_geometry_reads_each_occurrence_of_the_design_once() {
    let mut s = Session::default();
    for (name, x) in [("Base", 0.0), ("Crank", 20.0), ("Coupler", 40.0), ("Rocker", 60.0)] {
        part(&mut s, name, &[block([x, 0.0, 0.0], [x + 10.0, 10.0, 10.0], "new")]);
    }
    let base = occurrence(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for (name, a, b, x) in
        [("Crank pin", "Base", "Crank", 15.0), ("Coupler pin", "Crank", "Coupler", 35.0), ("Rocker pin", "Coupler", "Rocker", 55.0)]
    {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5, 5], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": name}));
    }
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Crank", "Coupler", "Rocker"]}));
    super::OCCURRENCES_READ.with(|c| c.set(0));
    let g = super::ContactGeometry::new(&s).unwrap();
    assert_eq!(g.bodies.len(), 4);
    assert_eq!(s.doc.occurrences.len(), 4);
    assert_eq!(super::OCCURRENCES_READ.with(Cell::get), 4, "each occurrence once");
}

/// A body added to a part between two drives is found under that part by the second: the slider,
/// clear of it on the first drive, stops on it.
#[test]
fn a_body_added_to_a_part_between_two_drives_stops_the_next_one() {
    let mut s = slider();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 12}));
    assert!((rail_value(&s) - 12.0).abs() < 1e-9);
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 10, "height": 10, "corner": [14, 0, 0], "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    assert_eq!(super::ContactGeometry::new(&s).unwrap().bodies.len(), 3);
    let result = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -30}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    assert!((rail_value(&s) - 6.0).abs() < 2e-3, "stopped on the added body, not on the part's first: {}", rail_value(&s));
}

#[test]
fn revolute_cannot_cross_a_blocker_between_clear_endpoints() {
    let mut s = Session::default();
    for (name, corner) in [("Arm", [20, -2, -2]), ("Blocker", [-2, 20, -2])] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": corner}));
    }
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Arm", "point": [0,0,0]}, "flip": true, "name": "Pivot"}),
    );
    run(&mut s, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Pivot", "value": "180 deg"}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let angle = s.doc.assembly.joints.iter().find(|j| j.name == "Pivot").unwrap().values[0];
    assert!(angle > 60_f64.to_radians() && angle < 90_f64.to_radians(), "angle={angle}");
    let arm = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, occurrence(&s, "Arm")), Vec3::new(22.0, 0.0, 0.0));
    assert!(arm.y > 20.0 && arm.x > 2.0, "{arm:?}");
}

#[test]
fn linked_slider_uses_effective_travel_for_contact() {
    let mut s = slider();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Input"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Input", "point": [0,0,0]}, "flip": true, "name": "Input Joint"}),
    );
    run(&mut s, "joint.drive", json!({"joint": "Input Joint", "value": 1}));
    run(&mut s, "joint.motion_link", json!({"a": "Input Joint", "b": "Rail", "ratio": 10}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Input Joint", "value": -3}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let input = s.doc.assembly.joints.iter().find(|j| j.name == "Input Joint").unwrap().values[0];
    assert!(input.abs() < 2e-4, "{input}");
}

#[test]
fn motion_play_and_sparse_export_share_swept_contact_checks() {
    let mut s = slider();
    run(&mut s, "motion.study", json!({"name": "Crossing", "steps": 100, "keys": [{"joint": "Rail", "points": [[0,10], [100,-30]]}]}));
    let doc = s.doc.clone();
    let exported = run(&mut s, "motion.export", json!({"study": "Crossing", "samples": 2}));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "export leaves document untouched");
    assert!(exported["samples"][1]["stopped_by_contact"].is_object(), "{exported}");
    let played = run(&mut s, "motion.play", json!({"study": "Crossing", "step": 100}));
    assert!(played["stopped_by_contact"].is_object(), "{played}");
    assert!(rail_value(&s).abs() < 2e-3);
}

/// A drive that needs more positions checked than the budget allows is refused, and the design is as it
/// was: the block sent 100 m away from the other, its gap doubling about every position, takes some 14,
/// and the test lets it check 4.
#[test]
fn over_budget_sweep_errors_and_restores_document() {
    use crate::cmd::motion::contact_sweep::counts;
    let mut s = slider();
    let doc = s.doc.clone();
    counts::checks(Some(4));
    let error = s.execute("joint.drive", &json!({"joint": "Rail", "value": 100000})).unwrap_err();
    counts::checks(None);
    assert!(error.to_string().contains("sampling budget"), "{error}");
    assert_eq!(*s.doc, *doc);
    assert!((rail_value(&s) - 10.0).abs() < 1e-6);
}

/// A body meshed past the contact mesh limit is named with where it is placed, its triangle and
/// vertex counts against the limits, the chord, and its faces with the most triangles; Joint Sweep,
/// Find Limits and Interference give that reason without the advice to list fewer parts, which
/// does not raise the limit.
#[test]
fn a_body_meshed_past_the_limit_is_named_with_its_counts() {
    let mut s = slider();
    run(&mut s, "motion.study", json!({"name": "Slide", "steps": 4, "keys": [{"joint": "Rail", "points": [[0, 10], [4, 0]]}]}));
    for (command, p) in [
        ("joint.sweep", json!({"joint": "Rail", "from": 10, "to": 0})),
        ("joint.find_limits", json!({"joint": "Rail"})),
        ("motion.interference", json!({"study": "Slide"})),
    ] {
        let error = super::with_triangle_limit(4, || s.execute(command, &p)).unwrap_err().to_string();
        let named = ["A:1", "B:1"].iter().any(|place| {
            s.model.state().bodies.iter().any(|b| error.contains(&format!("body `{}` in `{place}` is too finely meshed for a contact sweep", b.name)))
        });
        assert!(named, "{command}: {error}");
        assert!(error.contains("12 triangles (at most 4) and 24 vertices"), "{command}: {error}");
        assert!(error.contains("chord of 0.0173 mm"), "{command}: {error}");
        assert!(error.contains("most triangles on face "), "{command}: {error}");
        assert!(error.contains("sliver or very small feature"), "{command}: {error}");
        assert!(!error.contains("list the `occurrences`"), "{command}: {error}");
    }
}

#[test]
fn thin_tilted_plates_cannot_cross_between_axis_bound_samples() {
    let mut s = Session::default();
    let normal = solidcraft_doc::apply_vector(&solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0), 55_f64.to_radians()), Vec3::Z);
    for name in ["Plate A", "Plate B"] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 0.05, "corner": [-5,-5,-0.025], "body_name": name}));
        run(&mut s, "solid.move", json!({"bodies": [name], "axis": [1,1,0], "angle": "55 deg"}));
    }
    let (a, b) = (occurrence(&s, "Plate A"), occurrence(&s, "Plate B"));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": normal * 2.0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "slider", "a": "Plate A", "b": "Plate B", "at": {"occurrence": 0, "point": [0,0,0], "z": normal}, "name": "Slide"}),
    );
    run(&mut s, "contact.create", json!({"occurrences": ["Plate A", "Plate B"]}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Slide", "value": -4}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().values[0];
    assert!(value > -2.0 && value < -1.9, "{value}");
}

/// A slider carrying a sphere or a box with a rounded edge stops where it meets a block 5 mm
/// away (the sphere's and the box's near sides at x = 15, the block's at 10): ordinary curved
/// bodies sweep within the contact sampling budget, however their faces are meshed.
#[test]
fn ordinary_curved_bodies_stop_at_their_contact_within_the_sampling_budget() {
    for curved in ["sphere", "fillet"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Blocker"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,-5,-5]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Curved"}));
        if curved == "sphere" {
            run(&mut s, "solid.sphere", json!({"radius": 5, "center": [20,0,0]}));
        } else {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [15,-5,-5]}));
            run(&mut s, "solid.fillet", json!({"edges": [[15,-5,0]], "radius": 2}));
        }
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "slider", "a": 0, "b": "Curved", "at": {"occurrence": 0, "point": [0,0,0], "z": [1,0,0]}, "name": "Slide"}),
        );
        run(&mut s, "contact.create", json!({"occurrences": ["Blocker", "Curved"]}));
        let result = run(&mut s, "joint.drive", json!({"joint": "Slide", "value": -30}));
        assert!(result["stopped_by_contact"].is_object(), "{curved}: {result}");
        let value = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().values[0];
        assert!(value > -5.02 && value < -4.9, "{curved}: {value}");
    }
}

#[test]
fn initially_overlapping_assembly_can_move_out_for_recovery() {
    let mut s = slider();
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    assert!(!run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    let result = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!(result["stopped_by_contact"].is_null(), "recovery must not stick: {result}");
    assert!((rail_value(&s) - 10.0).abs() < 1e-6);
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// A component of its own called `name`, with the bodies `parts` make in it.
fn part(s: &mut Session, name: &str, parts: &[(&str, Value)]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": name}));
    for (command, p) in parts {
        run(s, command, p.clone());
    }
}

/// `b` joined to the world by a `kind` joint along or about `z` through the origin, in a contact set
/// with `a`.
fn jointed(s: &mut Session, kind: &str, z: [f64; 3], a: &str, b: &str) {
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": z});
    run(s, "joint.as_built", json!({"type": kind, "a": 0, "b": b, "at": at, "name": "Joint"}));
    run(s, "contact.create", json!({"occurrences": [a, b]}));
}

/// Drives the joint of [`jointed`]: where it ends, and whether contact stopped it.
fn drive(s: &mut Session, value: Value) -> (f64, bool) {
    let result = run(s, "joint.drive", json!({"joint": "Joint", "value": value}));
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    (value, result["stopped_by_contact"].is_object())
}

/// How many pairs of the design's contact sets are decided on outlines where they stand.
fn flat_pairs(s: &Session) -> usize {
    let g = super::ContactGeometry::new(s).unwrap();
    let frames = g.frames(s).unwrap();
    g.pairs.iter().filter(|(a, b, ..)| g.flat_pair((*a, *b), &frames).is_some()).count()
}

/// An arm 24 wide with a round end, from the origin along x, its underside at `z`.
fn arm(s: &mut Session, z: f64) {
    let end = json!({"radius": 12, "height": 10, "base": [120, 0, z], "operation": "join"});
    part(s, "Arm", &[("solid.box", json!({"length": 120, "width": 24, "height": 10, "corner": [0, -12, z]})), ("solid.cylinder", end)]);
}

/// Where the arm's side meets a post of radius 10 at (70, 70), turning about z from x: 22 from the
/// post's centre to the arm's middle line; and how far along the arm.
fn arm_meets_post() -> (f64, f64) {
    let out = 70_f64.det_hypot(70.0);
    (std::f64::consts::FRAC_PI_4 - (22.0 / out).det_asin(), (out * out - 22.0 * 22.0).sqrt())
}

/// An arm turned into a round post, both flat parts, comes to rest within a thousandth of a millimetre
/// of it and not past it, from wherever it starts.
#[test]
fn a_flat_arm_stops_on_a_round_post() {
    let mut s = Session::default();
    part(&mut s, "Post", &[("solid.cylinder", json!({"radius": 10, "height": 10, "base": [70, 70, 0]}))]);
    arm(&mut s, 0.0);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Post", "Arm");
    assert_eq!(flat_pairs(&s), 1);
    let (want, lever) = arm_meets_post();
    assert!((want.to_degrees() - 32.159_745).abs() < 1e-6);
    for from in ["0 deg", "-70 deg", "31.7 deg"] {
        assert!(!drive(&mut s, json!(from)).1);
        for _ in 0..2 {
            let (angle, stopped) = drive(&mut s, json!("80 deg"));
            let gap = (want - angle) * lever;
            assert!(stopped && gap > 0.0 && gap < 1e-3, "from {from}: {} deg, {gap} mm short", angle.to_degrees());
        }
    }
}

/// The same arm lying on a plate the post stands on, their faces together or a rounding error off it
/// either way: it turns freely on the plate, and stops on the post.
#[test]
fn an_arm_turns_on_the_plate_it_rests_on_and_stops_on_its_post() {
    for off in [0.0, 1e-9, -1e-9] {
        let mut s = Session::default();
        let post = json!({"radius": 10, "height": 20, "base": [70, 70, 0], "operation": "join"});
        part(
            &mut s,
            "Plate",
            &[("solid.box", json!({"length": 300, "width": 300, "height": 10, "corner": [-150, -150, -10]})), ("solid.cylinder", post)],
        );
        arm(&mut s, off);
        jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Plate", "Arm");
        let (angle, stopped) = drive(&mut s, json!("-90 deg"));
        assert!(!stopped && (angle + std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{off}: {angle}");
        let (want, lever) = arm_meets_post();
        for _ in 0..2 {
            let (angle, stopped) = drive(&mut s, json!("80 deg"));
            let gap = (want - angle) * lever;
            assert!(stopped && gap > 0.0 && gap < 1e-3, "{off}: {} deg, {gap} mm short", angle.to_degrees());
        }
    }
}

/// A block resting on a plate, its cap on the plate's or a rounding error off it either way: pressed
/// into the plate it stays where it is, and it can be lifted off and put back.
#[test]
fn a_block_resting_on_a_plate_cannot_be_pressed_into_it() {
    for off in [0.0, 1e-9, -1e-9, 1e-7, -1e-7] {
        let mut s = Session::default();
        part(&mut s, "Plate", &[("solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}))]);
        part(&mut s, "Block", &[("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 40, 10.0 + off]}))]);
        jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Block");
        for _ in 0..2 {
            let (value, stopped) = drive(&mut s, json!(-5));
            assert!(stopped && value.abs() <= 1e-6, "{off}: {value}");
        }
        let (value, stopped) = drive(&mut s, json!(5));
        assert!(!stopped && (value - 5.0).abs() < 1e-9, "{off}: {value}");
        let (value, stopped) = drive(&mut s, json!(-5));
        assert!(stopped && value > -1e-6 && value < 1e-3, "{off}: {value}");
    }
}

/// A stepped plug slides down into a pocket: its foot goes in with 0.5 mm of room all round, and its
/// flange meets the top of the block after 31 - 20 = 11, before the foot, at 25, would meet the
/// pocket's floor at 12.
#[test]
fn a_stepped_plug_stops_on_its_flange() {
    let mut s = Session::default();
    let pocket = json!({"length": 20, "width": 20, "height": 8, "corner": [10, 10, 12], "operation": "cut"});
    part(&mut s, "Block", &[("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0]})), ("solid.box", pocket)]);
    let flange = json!({"length": 30, "width": 30, "height": 5, "corner": [5, 5, 31], "operation": "join"});
    part(&mut s, "Plug", &[("solid.box", json!({"length": 19, "width": 19, "height": 6, "corner": [10.5, 10.5, 25]})), ("solid.box", flange)]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Plug");
    assert_eq!(flat_pairs(&s), 1);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-30));
        assert!(stopped && value > -11.0 && value < -11.0 + 1e-3, "{value}");
    }
}

/// Parts that are not flat along one direction are decided on their faces: a chamfered block, its near
/// side at x = 15, and a box turned about (1, 1, 1), slid at a wall at x = 10.
#[test]
fn parts_not_flat_along_one_direction_stop_on_their_faces() {
    let turn = 30_f64.to_radians();
    // How far the box, 5 from its middle to each side, reaches along x: 5 times its axes' x put together.
    let (c, d) = (turn.det_cos(), (1.0 - turn.det_cos()) / 3.0);
    let reach = 5.0 * ((c + d).abs() + (d - turn.det_sin() / 3_f64.sqrt()).abs() + (d + turn.det_sin() / 3_f64.sqrt()).abs());
    let shape = |name: &str| match name {
        "chamfered" => ("solid.chamfer", json!({"edges": [[15, -5, 0], [15, 0, 5]], "distance": 2})),
        _ => ("solid.move", json!({"bodies": ["Body"], "axis": [1, 1, 1], "origin": [20, 0, 0], "angle": "30 deg"})),
    };
    for (name, want) in [("chamfered", -5.0), ("turned", -(20.0 - reach - 10.0))] {
        let mut s = Session::default();
        part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 50, "corner": [0, -25, -25]}))]);
        let block = json!({"length": 10, "width": 10, "height": 10, "corner": [15, -5, -5], "body_name": "Body"});
        part(&mut s, "Block", &[("solid.box", block), shape(name)]);
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Block");
        assert_eq!(flat_pairs(&s), 0, "{name}");
        let (value, stopped) = drive(&mut s, json!(-30));
        assert!(stopped && value > want - 1e-9 && value < want + 2.1 * touch(&s), "{name}: {value} {want}");
    }
}

/// A carriage of a box and a ball slides at a wall, its face at x = 10: the box is decided on outlines
/// and the ball on its faces in the same drive, and whichever is in front stops it. The ball's near
/// side is at 20 - 5 = 15, so it meets the wall after 5; the box's after how far its near face is from
/// the wall.
#[test]
fn a_flat_and_a_round_part_stop_one_drive_whichever_is_first() {
    for (front, want, tol) in [(17.0, -5.0, 1e-3), (13.0, -3.0, 1e-3), (15.5, -5.0, 1e-3), (14.5, -4.5, 1e-3)] {
        let mut s = Session::default();
        part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 20, "corner": [0, -10, -10]}))]);
        let ball = json!({"radius": 5, "center": [20, 25, 0], "operation": "new"});
        part(
            &mut s,
            "Carriage",
            &[("solid.box", json!({"length": 6, "width": 10, "height": 10, "corner": [front, -5, -5]})), ("solid.sphere", ball)],
        );
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Carriage");
        assert_eq!(flat_pairs(&s), 1, "one pair on outlines, one on faces");
        let (value, stopped) = drive(&mut s, json!(-30));
        // Short of contact, never past it.
        assert!(stopped && value > want - 2e-5 && value < want + tol, "{front}: {value}");
        // Where both are in the wall, the box is found on its outlines and the ball on its faces.
        let g = super::ContactGeometry::new(&s).unwrap();
        run(&mut s, "contact.enable_sets", json!({"enabled": false}));
        drive(&mut s, json!(-10));
        let mut flat: Vec<bool> = g.overlaps(&s, &mut super::Spent::default(), true).unwrap().iter().map(super::Overlap::is_flat).collect();
        flat.sort_unstable();
        assert_eq!(flat, [false, true], "{front}");
    }
}

/// A bar slides along x with a lug on top, under a roof with a rib hanging from it. The bar's end meets
/// the wall after 1.7, and before that the lug, as thick as the rib, meets the rib after `gap` and would
/// be past it after `gap` and twice that thickness: between two samples, 2.5 apart (a quarter of the
/// parts' width of 10), where the first finds the bar alone in the wall. It stops at the rib. (An upright hole in each part
/// leaves them one way to be read whole, with the lug and the bar in layers of their own; across the hole,
/// along x and y, they are read too, but after.)
#[test]
fn a_lug_stops_at_a_rib_passed_between_two_samples() {
    for (gap, thick) in [(0.4, 0.5), (0.2, 0.2), (1.0, 0.05), (0.02, 0.03)] {
        let mut s = Session::default();
        let block = |from: [f64; 2], z: [f64; 2], operation: &str| {
            let size = [from[1] - from[0], z[1] - z[0]];
            ("solid.box", json!({"length": size[0], "width": 10, "height": size[1], "corner": [from[0], 0, z[0]], "operation": operation}))
        };
        let hole = |x: f64| ("solid.cylinder", json!({"radius": 1, "height": 30, "base": [x, 5, 0], "operation": "cut"}));
        let rib = -10.0 + gap;
        part(
            &mut s,
            "Frame",
            &[
                block([1.7, 20.0], [0.0, 20.0], "new"),
                block([-20.0, 20.0], [20.0, 30.0], "join"),
                block([rib, rib + thick], [11.0, 20.0], "join"),
                hole(15.0),
            ],
        );
        part(&mut s, "Bar", &[block([-20.0, 0.0], [0.0, 10.0], "new"), block([-10.0 - thick, -10.0], [10.0, 19.0], "join"), hole(-15.0)]);
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Frame", "Bar");
        let g = super::ContactGeometry::new(&s).unwrap();
        assert_eq!((flat_pairs(&s), g.step), (1, 2.5));
        assert!(g.bodies.iter().all(|b| b.part().outlines().count() == 3), "read along z, and across the hole along x and y");
        let (value, stopped) = drive(&mut s, json!(10));
        // The frame's box is 40 x 10 x 30, and a touch a millionth of its diagonal.
        let bands = (gap - value) / (2600_f64.sqrt() * 1e-6);
        assert!(stopped && bands > 1.4 && bands < 2.1, "rib after {gap}: {value}, {bands} bands short");
    }
}

/// Two plates 40 x 30 x 10, each with a countersunk hole through its face, slide together along x from 5.3
/// apart, which no sample of the drive lands on. Along z the countersink is no wall, so the two are read along x (or y), where the holes are
/// across: they come to rest on their outlines, 1.5 to 2 touches short, a touch a millionth of a plate's
/// diagonal.
#[test]
fn plates_with_countersunk_holes_stop_on_their_outlines() {
    let mut s = Session::default();
    let plate = |x: f64| {
        let hole = json!({"position": [x + 20.0, 15, 10], "diameter": 6, "type": "countersink", "cs_diameter": 12, "cs_angle": 90});
        [("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [x, 0, 0]})), ("solid.hole", hole)]
    };
    part(&mut s, "Base", &plate(0.0));
    part(&mut s, "Slide", &plate(45.3));
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Base", "Slide");
    assert_eq!(flat_pairs(&s), 1);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-30));
        let bands = (5.3 + value) / (2600_f64.sqrt() * 1e-6);
        assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
    }
}

/// A short upright pin, 2 long, in a hole of radius 2 drilled across a plate 40 x 30 x 10 along y (its
/// axis at x = 20, z = 5), driven up into the hole's ceiling, straight or slanting along x as well, to
/// 3 along, in the plate. Its far top corner reaches the hole's wall first. Across the pin's levels the
/// hole is as wide as at the top one, but nearer the top of the hole, over the pin's corner, it is
/// narrower: the distance in the plane to the wall at the pin's levels is more than the corner has to
/// go, up to about 10 times for the thinnest pin, so it is no gap for a move up. Closed in on from the
/// start toward a placement just past the contact (in the hole's layer alone), the pin comes to rest
/// clear of the plate and short of the contact; the drive stops short of it too, on the solids' meshes
/// (taken as nearer by their chord tolerances).
#[test]
fn a_pin_driven_up_a_hole_across_stops_short_of_its_ceiling() {
    // The pin's radius, how far off the hole's axis along x and where its foot starts, and the direction.
    let cases = [
        (0.9, 0.0, 4.0, [0.0, 0.0, 1.0]),
        (0.5, 0.0, 4.0, [0.0, 0.0, 1.0]),
        (0.2, 0.0, 4.0, [0.0, 0.0, 1.0]),
        (0.2, 0.3, 3.5, [0.0, 0.0, 1.0]),
        (0.9, 0.0, 4.0, [1.0, 0.0, 1.0]),
        (0.2, 0.0, 4.0, [1.0, 0.0, 1.0]),
    ];
    let mut wrong = Vec::new();
    for (radius, off, foot, way) in cases {
        let mut s = Session::default();
        let hole = json!({"radius": 2, "height": 40, "base": [20, -5, 5], "axis": [0, 1, 0], "operation": "cut"});
        part(&mut s, "Plate", &[("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})), ("solid.cylinder", hole)]);
        part(&mut s, "Pin", &[("solid.cylinder", json!({"radius": radius, "height": 2, "base": [20.0 + off, 15, foot]}))]);
        jointed(&mut s, "slider", way, "Plate", "Pin");
        assert_eq!(flat_pairs(&s), 1, "{radius} {off} {foot} {way:?}");
        // Where the far top corner, `radius` further from the axis than the pin's middle, is 2 from it.
        let along = 1.0 / way[0].det_hypot(way[2]);
        let out = |d: f64| (off + radius + way[0] * along * d).det_hypot(foot + 2.0 - 5.0 + way[2] * along * d) - 2.0;
        let (mut lo, mut hi) = (0.0, 3.0);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if out(mid) < 0.0 { lo = mid } else { hi = mid }
        }
        let g = super::ContactGeometry::new(&s).unwrap();
        let clear = |s: &Session| g.overlaps(s, &mut super::Spent::default(), true).unwrap().is_empty();
        // Closed in on from the start toward 0.005 past the contact, the drive's contact off.
        run(&mut s, "contact.enable_sets", json!({"enabled": false}));
        let place = |s: &mut Session, along: f64| {
            run(s, "joint.drive", json!({"joint": "Joint", "value": along}));
        };
        place(&mut s, lo + 0.005);
        let hits = g.overlaps(&s, &mut super::Spent::default(), true).unwrap();
        assert!(!hits.is_empty());
        let rest = {
            let mut stand = |t: f64| -> Result<std::sync::Arc<super::Stand>> {
                place(&mut s, t);
                Ok(std::sync::Arc::new(super::Stand { t, frames: g.frames(&s)? }))
            };
            let hi = stand(lo + 0.005).unwrap();
            let at = stand(0.0).unwrap();
            g.close_in(&mut stand, at, &hi, &hits, &mut super::MAX_ADVANCES.clone(), &mut super::Spent::default()).unwrap().t
        };
        place(&mut s, rest);
        let rested = clear(&s);
        place(&mut s, 0.0);
        run(&mut s, "contact.enable_sets", json!({"enabled": true}));
        let (value, stopped) = drive(&mut s, json!(3));
        let short = lo - value;
        let told = format!(
            "radius {radius}, {off} off, foot {foot}, {way:?}: contact at {lo}; closed in to {rest}, clear {rested}; drive stopped {stopped} at {value}, {short} short, clear {}",
            clear(&s)
        );
        eprintln!("{told}");
        if !(rested && rest < lo && stopped && clear(&s) && short > 0.0 && short < 0.15) {
            wrong.push(told);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Closing in asks of each placement both the gap of the flat parts that passed into each other and
/// whether a move from there keeps the levels they share. The flat parts made once for both questions
/// answer them as flat parts made afresh for each do, placement by placement, and those made at the
/// placement before answer otherwise: flat parts kept from another placement would be caught. Whether a
/// pair rests there makes each pair once where it stands (and once where the move ends, where its
/// levels are narrowed). A pin in a hole across a plate, its layer narrowed to the pin's levels, driven
/// up toward the hole's ceiling, and an arm turned into a post, nothing narrowed.
#[test]
fn flat_parts_made_once_at_a_placement_answer_as_made_afresh() {
    let mut pin = Session::default();
    let hole = json!({"radius": 2, "height": 40, "base": [20, -5, 5], "axis": [0, 1, 0], "operation": "cut"});
    part(&mut pin, "Plate", &[("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})), ("solid.cylinder", hole)]);
    part(&mut pin, "Pin", &[("solid.cylinder", json!({"radius": 0.5, "height": 2, "base": [20, 15, 4]}))]);
    jointed(&mut pin, "slider", [0.0, 0.0, 1.0], "Plate", "Pin");
    let mut arm_on_post = Session::default();
    part(&mut arm_on_post, "Post", &[("solid.cylinder", json!({"radius": 10, "height": 10, "base": [70, 70, 0]}))]);
    arm(&mut arm_on_post, 0.0);
    jointed(&mut arm_on_post, "revolute", [0.0, 0.0, 1.0], "Post", "Arm");
    // The pin's far top corner meets the hole's wall after 0.936, the arm the post at 32.16 deg.
    let cases = [
        (pin, [0.0, 0.2, 0.4, 0.6, 0.8].map(|v| json!(v)), json!(3), true),
        (arm_on_post, ["0 deg", "10 deg", "20 deg", "28 deg", "31 deg"].map(|v| json!(v)), json!("40 deg"), false),
    ];
    for (mut s, way, past, narrowed) in cases {
        let g = super::ContactGeometry::new(&s).unwrap();
        // The gap of the one pair, and whether it keeps a stand-off.
        let gap_of = |at: &super::FlatsAt<'_, '_>, levels_kept: bool| {
            let mut placed = vec![None; g.bodies.len()];
            g.gap(&at.pairs[0], at.flats[0].as_ref(), at.frames, levels_kept, &mut placed, &mut super::Spent::default()).unwrap()
        };
        run(&mut s, "contact.enable_sets", json!({"enabled": false}));
        let mut frames_at = |value: &Value| {
            run(&mut s, "joint.drive", json!({"joint": "Joint", "value": value}));
            (g.frames(&s).unwrap(), g.overlaps(&s, &mut super::Spent::default(), true).unwrap())
        };
        let (beyond, hits) = frames_at(&past);
        assert!(hits.len() == 1 && hits.iter().all(super::Overlap::is_flat), "{past}");
        let placements: Vec<Vec<Mat>> = way
            .iter()
            .map(|v| {
                let (frames, met) = frames_at(v);
                assert!(met.is_empty(), "clear at {v}");
                frames
            })
            .collect();
        for (k, from) in placements.iter().enumerate() {
            let to = placements.get(k + 1).unwrap_or(&beyond);
            let kept_afresh = g.keeps_levels(&g.flats_at(from, &hits), to);
            let (gap_afresh, stands_off) = gap_of(&g.flats_at(from, &hits), kept_afresh);
            let here = g.flats_at(from, &hits);
            assert_eq!(here.flats.iter().filter(|f| f.as_ref().is_some_and(|f| f.is_narrowed())).count(), usize::from(narrowed), "{k}");
            let kept = g.keeps_levels(&here, to);
            assert_eq!(kept, kept_afresh, "{k}");
            let gap = gap_of(&here, kept).0;
            assert_eq!(gap.to_bits(), gap_afresh.to_bits(), "{k}: {gap} against {gap_afresh}");
            // Asked again for a move that keeps the levels or one that leaves them, as closing in asks.
            for levels_kept in [true, false] {
                let afresh = gap_of(&g.flats_at(from, &hits), levels_kept).0;
                assert_eq!(gap_of(&here, levels_kept).0.to_bits(), afresh.to_bits(), "{k} {levels_kept}");
            }
            // (On the outlines: where the levels are left, the pin's gap is measured on the solids.)
            if let Some(before) = k.checked_sub(1).and_then(|j| placements.get(j)) {
                let (stale, own) = (gap_of(&g.flats_at(before, &hits), true).0, gap_of(&here, true).0);
                assert!(stale != own, "{k}: the placement before answers {stale}, this one {own}");
            }
            super::FLAT_PAIRS.with(|c| c.set(0));
            let rest = g.at_rest(from, to, &hits, &mut super::Spent::default()).unwrap();
            assert_eq!(super::FLAT_PAIRS.with(Cell::get), 1 + usize::from(narrowed), "{k}: made once where it stands");
            let (stand_off, near) = g.rest_band(stands_off);
            assert_eq!(rest, gap_afresh - stand_off <= near, "{k}");
        }
    }
}

/// A rod slides down a bore along its own axis, a collar on it above a lip in the bore. The rod's end
/// meets the floor after 1.7, and before that the collar, 0.5 thick as the lip is, meets the lip after 0.4
/// and would be through it after 1.4. The samples are over 3 apart, and the first finds the rod alone in
/// the floor: the collar is over the lip at one end of the way there and under it at the other. It stops
/// on the lip.
#[test]
fn a_collar_stops_on_a_lip_passed_between_two_samples() {
    let mut s = Session::default();
    let round = |r: f64, from: f64, to: f64, operation: &str| {
        ("solid.cylinder", json!({"radius": r, "height": to - from, "base": [0, 0, from], "operation": operation}))
    };
    let housing = ("solid.box", json!({"length": 30, "width": 30, "height": 40, "corner": [-15, -15, 0]}));
    part(&mut s, "Housing", &[housing, round(10.0, 5.0, 20.0, "cut"), round(6.0, 20.0, 20.5, "cut"), round(10.0, 20.5, 40.0, "cut")]);
    part(&mut s, "Rod", &[round(4.0, 6.7, 50.0, "new"), round(7.0, 20.9, 21.4, "join")]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Housing", "Rod");
    let g = super::ContactGeometry::new(&s).unwrap();
    assert!(flat_pairs(&s) == 1 && g.step > 3.0, "{}", g.step);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-30));
        // The housing's box is 30 x 30 x 40, and a touch a millionth of its diagonal.
        let bands = (0.4 + value) / (3400_f64.sqrt() * 1e-6);
        assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
    }
}

/// One body 20 m long does not keep the others apart: a touch is a thousandth of a millimetre at most.
/// The block is 5.3 from the wall, which no sample of the drive lands on.
#[test]
fn a_large_body_does_not_keep_small_ones_apart() {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 20000, "height": 20, "corner": [0, -10000, 0]}))]);
    part(&mut s, "Block", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [15.3, 0, 0]}))]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Block");
    let (value, stopped) = drive(&mut s, json!(-30));
    assert!(stopped && value + 5.3 > 1.4e-3 && value + 5.3 < 2.1e-3, "{value}");
}

/// The post in a component of a component that is turned and moved to where the arm meets it.
#[test]
fn a_part_in_a_moved_component_stops_the_arm_where_it_stands() {
    let mut s = Session::default();
    part(
        &mut s,
        "Holder",
        &[("component.create", json!({"name": "Post"})), ("solid.cylinder", json!({"radius": 10, "height": 10, "base": [30, 0, 0]}))],
    );
    let holder = occurrence(&s, "Holder");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": false}));
    // A quarter turn about z takes the post's (30, 0) to (0, 30), and the move to (70, 70).
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "axis": [0, 0, 1], "angle": "90 deg", "translate": [70, 40, 0]}));
    arm(&mut s, 0.0);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Holder", "Arm");
    assert_eq!(flat_pairs(&s), 1);
    let (want, lever) = arm_meets_post();
    let (angle, stopped) = drive(&mut s, json!("80 deg"));
    let gap = (want - angle) * lever;
    assert!(stopped && gap > 0.0 && gap < 1e-3, "{} deg, {gap} mm short", angle.to_degrees());
}

/// Flat parts past the outlines' budget are intersected, and stop the same motion at the same place.
#[test]
fn flat_parts_past_the_outlines_budget_stop_on_their_solids() {
    let mut s = slider();
    let g = super::ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    // From 10, the gap between the two boxes, to -5, half way into each other.
    let mut place = |s: &mut Session, t: f64| {
        run(s, "joint.drive", json!({"joint": "Rail", "value": 10.0 - 15.0 * t}));
    };
    for compared in [0, super::MAX_COMPARED] {
        let mut spent = super::Spent { compared, ..Default::default() };
        place(&mut s, 0.0);
        assert!(g.overlaps(&s, &mut spent, true).unwrap().is_empty());
        place(&mut s, 1.0);
        let hits = g.overlaps(&s, &mut spent, true).unwrap();
        assert_eq!(hits.iter().map(super::Overlap::is_flat).collect::<Vec<_>>(), [compared == 0]);
        let (t, hits) = g.first_contact(&mut s, &mut place, super::Bracket { lo: 0.0, hi: 1.0, hits }, &mut spent).unwrap();
        let gap = 10.0 - 15.0 * t;
        assert!(hits.len() == 1 && gap > -1e-9 && gap < 1e-4, "{compared}: {gap}");
    }
}

/// A box `from` to `to` along x and `z`, 10 wide from y = 0, made by `operation`.
fn slab(from: f64, to: f64, z: [f64; 2], operation: &str) -> (&'static str, Value) {
    ("solid.box", json!({"length": to - from, "width": 10, "height": z[1] - z[0], "corner": [from, 0, z[0]], "operation": operation}))
}

/// The rib of [`a_lug_stops_at_a_rib_passed_between_two_samples`] (0.4 from the lug, both 0.5 thick)
/// as a body of its own: the drive samples a quarter of its thickness apart, finds the lug in it, and
/// stops there, 0.4 along, not at the wall after 1.7.
#[test]
fn a_lug_stops_at_a_rib_of_its_own() {
    let mut s = Session::default();
    let hole = |x: f64| ("solid.cylinder", json!({"radius": 1, "height": 30, "base": [x, 5, 0], "operation": "cut"}));
    let rib = -9.6;
    part(
        &mut s,
        "Frame",
        &[slab(1.7, 20.0, [0.0, 20.0], "new"), slab(-20.0, 20.0, [20.0, 30.0], "join"), hole(15.0), slab(rib, rib + 0.5, [11.0, 20.0], "new")],
    );
    part(&mut s, "Bar", &[slab(-20.0, 0.0, [0.0, 10.0], "new"), slab(-10.5, -10.0, [10.0, 19.0], "join"), hole(-15.0)]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Frame", "Bar");
    let g = super::ContactGeometry::new(&s).unwrap();
    assert_eq!((g.bodies.len(), g.step), (3, 0.125));
    let (value, stopped) = drive(&mut s, json!(10));
    let bands = (0.4 - value) / (2600_f64.sqrt() * 1e-6);
    assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
}

/// The stepped plug of [`a_stepped_plug_stops_on_its_flange`] closed in on with the outlines' budget
/// spent at the sample and the intersections' too: the search of the way there runs out of work,
/// which the drive is told, instead of a contact where it started.
#[test]
fn running_out_of_work_on_the_way_to_a_contact_is_no_contact() {
    let mut s = Session::default();
    let pocket = json!({"length": 20, "width": 20, "height": 8, "corner": [10, 10, 12], "operation": "cut"});
    part(&mut s, "Block", &[("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0]})), ("solid.box", pocket)]);
    let flange = json!({"length": 30, "width": 30, "height": 5, "corner": [5, 5, 31], "operation": "join"});
    part(&mut s, "Plug", &[("solid.box", json!({"length": 19, "width": 19, "height": 6, "corner": [10.5, 10.5, 25]})), ("solid.box", flange)]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Plug");
    let g = super::ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    // From where it stands to 15 down, 4 past the flange's contact.
    let mut place = |s: &mut Session, t: f64| {
        run(s, "joint.drive", json!({"joint": "Joint", "value": -30.0 * t}));
    };
    place(&mut s, 0.5);
    let frames = g.frames(&s).unwrap();
    let compared: usize = g.pairs.iter().filter_map(|(a, b, ..)| g.flat_pair((*a, *b), &frames)).map(|p| p.compared()).sum();
    let mut spent = super::Spent { compared: super::MAX_COMPARED - compared, intersections: super::MAX_INTERSECTIONS, ..Default::default() };
    let hits = g.overlaps(&s, &mut spent, true).unwrap();
    assert_eq!(hits.iter().map(super::Overlap::is_flat).collect::<Vec<_>>(), [true]);
    let found = g.first_contact(&mut s, &mut place, super::Bracket { lo: 0.0, hi: 0.5, hits }, &mut spent);
    match found {
        Err(e) => assert_eq!(super::ran_out(&e), Some("intersections"), "{e}"),
        Ok((t, hits)) => panic!("a contact at {t} with {}", hits.len()),
    }
}

/// A box from `lo` to `hi`, made by `operation`.
fn block(lo: [f64; 3], hi: [f64; 3], operation: &str) -> (&'static str, Value) {
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    ("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": lo, "operation": operation}))
}

/// A parallelogram linkage: two cranks 100 long, hanging from (0, 0, 100) and (0, 40, 100) on a base and
/// turning about x, carry a coupler 20 x 60 x 20 level round a circle. Driven from -0.0015 to 0.0025 rad
/// (in one sample), the coupler starts resting on the base's plate, dips 100 (1 - cos 0.0015) = 0.0001125
/// into it at the bottom of the circle, and comes up again before the end, where it is in the base's
/// wall. With the wall met past the dip (at 0.002 rad, 0.0000875 above the plate) the drive stops at the
/// wall, clear of the plate, having passed through the dip between two placements it checks; with the
/// wall met in the dip (at 0.0005 rad, 0.0001 into the plate) it finds the coupler in the plate there and
/// stays where it started. Unchanged main stays where it started in both: the coupler's gap to the base,
/// on which it rests, is none.
#[test]
fn a_level_part_carried_round_a_circle_into_its_base_between_two_samples() {
    let (r, from, to) = (100.0_f64, -0.0015_f64, 0.0025_f64);
    let (y0, z0) = (r * from.det_sin(), 100.0 - r * from.det_cos());
    let top = z0 - 20.0;
    for (wall_at, stop_at) in [(0.002_f64, Some(0.002_f64)), (0.0005, None)] {
        let mut s = Session::default();
        let wall = 50.0 + r * wall_at.det_sin();
        part(&mut s, "Base", &[block([-20.0, -30.0, -30.0], [20.0, 80.0, top], "new"), block([-20.0, wall, -30.0], [20.0, 80.0, 20.0], "join")]);
        part(&mut s, "Coupler", &[block([-10.0, y0 - 10.0, top], [10.0, y0 + 50.0, z0], "new")]);
        part(&mut s, "Crank", &[block([-1.0, y0 - 1.0, z0 + 20.0], [1.0, y0 + 1.0, z0 + 22.0], "new")]);
        part(&mut s, "Rocker", &[block([-1.0, y0 + 39.0, z0 + 20.0], [1.0, y0 + 41.0, z0 + 22.0], "new")]);
        let base = occurrence(&s, "Base");
        run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
        for (name, a, b, p) in [
            ("Joint", "Base", "Crank", [0.0, 0.0, 100.0]),
            ("Crank pin", "Crank", "Coupler", [0.0, y0, z0]),
            ("Rocker pin", "Coupler", "Rocker", [0.0, y0 + 40.0, z0]),
            ("Rocker", "Base", "Rocker", [0.0, 40.0, 100.0]),
        ] {
            let at = |o: &str| json!({"occurrence": o, "point": p, "z": [1, 0, 0]});
            let made = run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name}));
            assert_eq!(made["conflicts"].as_array().map(Vec::len), Some(0), "{made}");
        }
        run(&mut s, "contact.create", json!({"occurrences": ["Base", "Coupler"]}));
        let g = super::ContactGeometry::new(&s).unwrap();
        let (value, stopped) = drive(&mut s, json!(format!("{} deg", (to - from).to_degrees())));
        let angle = from + value;
        let frames = g.frames(&s).unwrap();
        assert!(g.overlaps(&s, &mut super::Spent::default(), true).unwrap().is_empty(), "{wall_at}: in the base at {angle}");
        assert!(g.pairs.iter().all(|(a, b, ..)| g.flat_pair((*a, *b), &frames).is_some()), "{wall_at}: decided on outlines");
        match stop_at {
            // The base's box is 40 x 110 x 50, and a touch a millionth of its diagonal.
            Some(at) => {
                let bands = r * (at.det_sin() - angle.det_sin()) / (16_200_f64.sqrt() * 1e-6);
                assert!(stopped && bands > 1.4 && bands < 2.1, "{wall_at}: {angle}, {bands} bands short");
            }
            None => assert!(stopped && value.abs() < 1e-12, "{wall_at}: {angle}"),
        }
    }
}

/// A parallelogram linkage: two cranks 100 long hang from (0, 0, 100) and (0, 40, 100) on a grounded
/// base and turn about x, carrying a coupler 20 x 60 x 20 level round a circle, 10 above the base's
/// plate, toward a wall of the base across y at `wall`. The coupler and the base are a contact set.
fn parallelogram_toward_a_wall(wall: f64) -> Session {
    let mut s = Session::default();
    part(
        &mut s,
        "Base",
        &[block([-20.0, -100.0, -50.0], [20.0, 200.0, -30.0], "new"), block([-20.0, wall, -30.0], [20.0, wall + 10.0, 40.0], "join")],
    );
    part(&mut s, "Coupler", &[block([-10.0, -10.0, -20.0], [10.0, 50.0, 0.0], "new")]);
    part(&mut s, "Crank", &[block([-1.0, -1.0, 20.0], [1.0, 1.0, 22.0], "new")]);
    part(&mut s, "Rocker", &[block([-1.0, 39.0, 20.0], [1.0, 41.0, 22.0], "new")]);
    let base = occurrence(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for (name, a, b, p) in [
        ("Joint", "Base", "Crank", [0.0, 0.0, 100.0]),
        ("Crank pin", "Crank", "Coupler", [0.0, 0.0, 0.0]),
        ("Rocker pin", "Coupler", "Rocker", [0.0, 40.0, 0.0]),
        ("Rocker", "Base", "Rocker", [0.0, 40.0, 100.0]),
    ] {
        let at = |o: &str| json!({"occurrence": o, "point": p, "z": [1, 0, 0]});
        let made = run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name}));
        assert_eq!(made["conflicts"].as_array().map(Vec::len), Some(0), "{made}");
    }
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Coupler"]}));
    s
}

/// The design `joint.drive` of the parallelogram's crank to `value` leaves, as JSON, and the reply.
fn driven(s: &mut Session, value: &str) -> (String, Value) {
    let reply = run(s, "joint.drive", json!({"joint": "Joint", "value": value}));
    (s.doc.to_json(), reply)
}

/// A drive with contact sets on finds where its joints end by placing the design there and putting it
/// back: no copy of the session is made for it, and the design is copied once fewer.
#[test]
fn a_drive_finds_where_its_joints_end_without_a_copy_of_the_session() {
    let mut s = parallelogram_toward_a_wall(150.0);
    crate::tests::doc_copies::take();
    let (_, reply) = driven(&mut s, "20 deg");
    assert!(reply["stopped_by_contact"].is_null(), "{reply}");
    // Placed at the start, then at the end and back (the design the end is kept in is shared, so it
    // is copied for the way back): a copy of the session placed at the end made one more.
    assert_eq!(crate::tests::doc_copies::take(), 2);
}

/// The end a drive finds is the one the design has when it is driven: the coupler, made 5 longer
/// toward the wall between two drives, stops on it 5 sooner; and a drive that ends clear of the wall
/// places the parallelogram as a drive with contact sets off does.
#[test]
fn a_drive_after_its_linkage_changes_ends_where_the_changed_linkage_does() {
    let mut s = parallelogram_toward_a_wall(60.0);
    let angle = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    // The coupler's end, 50 + `reach` along y, meets the wall at 60 where 100 sin a = 10 - reach.
    for reach in [0.0, 5.0] {
        if reach > 0.0 {
            run(&mut s, "joint.drive", json!({"joint": "Joint", "value": "0 deg"}));
            run(&mut s, "component.activate", json!({"component": "Coupler"}));
            let (command, p) = block([-10.0, 50.0, -20.0], [10.0, 50.0 + reach, 0.0], "join");
            run(&mut s, command, p);
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        let (_, reply) = driven(&mut s, "40 deg");
        let hand = ((10.0 - reach) / 100.0_f64).det_asin();
        assert!(reply["stopped_by_contact"].is_object(), "{reply}");
        assert!(angle(&s) <= hand && hand - angle(&s) < 1e-5, "{reach}: {} by hand {}", angle(&s).to_degrees(), hand.to_degrees());
    }
    let mut off = s.scratch();
    run(&mut off, "contact.enable_sets", json!({"enabled": false}));
    for t in [&mut s, &mut off] {
        driven(t, "-30 deg");
    }
    assert_eq!(angle(&s).to_bits(), angle(&off).to_bits());
    let placed = |s: &Session| s.doc.occurrences.iter().map(|o| (o.id, format!("{:?}", o.transform))).collect::<Vec<_>>();
    assert_eq!(placed(&s), placed(&off));
}

// ---- Pairs of bodies held still between two checks (#28207) ----
// A cached answer must match a fresh measurement, including the work budget.

thread_local! {
    /// Pairs the reference measured with an empty cache.
    static REF_MEASURED: Cell<usize> = const { Cell::new(0) };
}

fn uncached<T>(g: &ContactGeometry, check: impl FnOnce(&ContactGeometry) -> T) -> T {
    let before = measured();
    let fresh =
        ContactGeometry { bodies: g.bodies.clone(), pairs: g.pairs.clone(), step: g.step, measured: Default::default(), cleared: Default::default() };
    let answer = check(&fresh);
    REF_MEASURED.with(|c| c.set(c.get() + measured() - before));
    MEASURED.with(|c| c.set(before));
    answer
}

// ---- Helpers ----

/// A plate with a post and a stop standing 5 deep in it, all three held still, and a block on a
/// slider along x 2 above the plate, beside neither: driven to between -35 and -15 it passes
/// through the post, to between 25 and 45 through the stop. All four are in one contact set, and
/// contact sets are off, so a drive goes where it is told. The geometry is made before that.
fn rig() -> (Session, ContactGeometry) {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([0.0, 0.0, 0.0], [100.0, 40.0, 10.0], "new")]);
    part(&mut s, "Post", &[block([10.0, 10.0, 5.0], [20.0, 20.0, 25.0], "new")]);
    part(&mut s, "Stop", &[block([70.0, 10.0, 5.0], [80.0, 20.0, 25.0], "new")]);
    for name in ["Base", "Post", "Stop"] {
        let o = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
    }
    part(&mut s, "Slider", &[block([35.0, 12.0, 12.0], [45.0, 22.0, 22.0], "new")]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slider", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Post", "Stop", "Slider"]}));
    let g = ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    (s, g)
}

/// Two assemblies, each holding one part of 180 blocks, every block's box meeting every other's: the
/// two parts' occurrences, and the two assemblies'.
fn crowded_assemblies() -> (Session, [u64; 2], [u64; 2]) {
    let mut s = Session::default();
    for (assembly, inner) in [("OuterA", "InnerA"), ("OuterB", "InnerB")] {
        part(&mut s, assembly, &[]);
        run(&mut s, "component.create", json!({"name": inner}));
        let seed = format!("{inner}Cube");
        run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 50, "corner": [0, 0, 0], "operation": "new", "body_name": seed}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": [seed], "dir1": [1, 0, 0], "count1": 15, "spacing1": 1, "dir2": [0, 1, 0], "count2": 12, "spacing2": 1}),
        );
    }
    let of = |names: [&str; 2]| names.map(|n| occurrence(&s, n));
    let (inner, outer) = (of(["InnerA", "InnerB"]), of(["OuterA", "OuterB"]));
    (s, inner, outer)
}

/// Bodies paired both as parts and as the assemblies the parts are in count once against the limit on
/// near pairs, and keep both pairings; sets alike, however many, do not pile up their pairs.
#[test]
fn pairs_held_by_several_sets_count_and_are_kept_once() {
    let (s, inner, outer) = crowded_assemblies();
    let (inner, outer) = (inner.to_vec(), outer.to_vec());
    let g = ContactGeometry::of_sets(&s, &[inner.clone(), outer]).unwrap();
    assert_eq!(g.pairs.len(), 2 * 180 * 180);
    assert!(g.pairs.len() > super::MAX_NEAR_PAIRS && 180 * 180 <= super::MAX_NEAR_PAIRS);
    g.within_limit(&s).unwrap();

    let g = ContactGeometry::of_sets(&s, &vec![inner; 200]).unwrap();
    assert_eq!(g.pairs.len(), 180 * 180);
    // `dedup` keeps the room the pairs took at their most.
    assert!(g.pairs.capacity() < 8 * g.pairs.len(), "room for {} pairs", g.pairs.capacity());
}

/// Asking of every pair whether it only turned in its place places each body once, not for each pair.
#[test]
fn a_turn_in_place_is_read_from_bodies_placed_once() {
    let (mut s, g) = rig();
    let start = s.doc.clone();
    let from = g.frames(&s).unwrap();
    drive(&mut s, json!(5));
    let placed = || super::PLACED.with(Cell::get);
    let before = placed();
    let asked = Cell::new(0);
    let turned = |i: usize, to: &[Mat]| {
        asked.set(asked.get() + 1);
        g.turned_in_frames(i, &from, to, 1e-6)
    };
    g.depths_but(&s, &mut 0, usize::MAX, 1e-3, turned).unwrap();
    assert_eq!((placed() - before, asked.get()), (g.bodies.len(), g.pairs.len()));
    assert!(g.pairs.len() > g.bodies.len());
    let to = g.frames(&s).unwrap();
    for i in 0..g.pairs.len() {
        assert_eq!(g.turned_in_frames(i, &from, &to, 1e-6), g.turned_in_place(i, &start, &s.doc, 1e-6), "pair {i}");
    }
}

fn measured() -> usize {
    MEASURED.with(Cell::get)
}

fn ref_measured() -> usize {
    REF_MEASURED.with(Cell::get)
}

/// The same answer to the bit, or the same error.
fn same<T: PartialEq + std::fmt::Debug>(new: &Result<T>, old: &Result<T>, what: &str) {
    match (new, old) {
        (Ok(x), Ok(y)) => assert_eq!(x, y, "{what}"),
        (Err(x), Err(y)) => assert_eq!(x.to_string(), y.to_string(), "{what}"),
        _ => panic!("{what}: {:?} against {:?}", new.as_ref().err().map(ToString::to_string), old.as_ref().err().map(ToString::to_string)),
    }
}

/// A hit with its depth as bits, so that the comparison is to the bit.
type Hit = (Member, Member, u64);

fn hit_bits(r: Result<ContactHits>) -> Result<(Vec<Hit>, bool)> {
    r.map(|(hits, complete)| (hits.into_iter().map(|(a, b, d)| (a, b, d.to_bits())).collect(), complete))
}

fn bracket_bits(d: ContactDepth) -> [u64; 2] {
    [d.lower.to_bits(), d.upper.to_bits()]
}

fn depth_bits(r: Result<Vec<ContactDepth>>) -> Result<Vec<[u64; 2]>> {
    r.map(|v| v.into_iter().map(bracket_bits).collect())
}

/// A fixed-seed generator.
struct Lcg(u64);

impl Lcg {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

// ---- Parity ----

/// Random drives (a third of them leaving the slider where it was), random budgets that run out
/// part way through a check, and both ways of stopping: every check answers, fails and counts its
/// work as a fresh query does, while the pairs held still are measured once.
#[test]
fn checks_on_random_drives_match_fresh_measurements() {
    let (mut s, g) = rig();
    let mut rng = Lcg(28_207);
    let mut value = 0.0;
    let (mut errors, mut hits_found, mut apart) = (0, 0, 0);
    for step in 0..80 {
        if !rng.draw().is_multiple_of(3) {
            value = (rng.draw() % 851) as f64 / 10.0 - 40.0;
        }
        drive(&mut s, json!(value));
        let budget = match rng.draw() % 3 {
            0 => usize::MAX,
            1 => super::MAX_WORK,
            _ => (rng.draw() % 12_000) as usize,
        };
        let start = (rng.draw() % 3_000) as usize;
        let all = rng.draw().is_multiple_of(2);
        let (mut new_work, mut old_work) = (start, start);
        let new = hit_bits(g.hits(&s, &mut new_work, budget, all));
        let old = hit_bits(uncached(&g, |fresh| fresh.hits(&s, &mut old_work, budget, all)));
        same(&new, &old, &format!("hits at step {step}, {value}, budget {budget}"));
        assert_eq!(new_work, old_work, "hits work at step {step}");
        errors += usize::from(new.is_err());
        hits_found += new.as_ref().map_or(0, |(hits, _)| hits.len());
        // A pair passed over by its boxes is one the kernel finds apart, for nothing.
        let frames = g.frames(&s).unwrap();
        let reach = g.reach_boxes(&frames);
        for i in (0..g.pairs.len()).filter(|i| super::boxes_apart(&reach, (g.pairs[*i].0, g.pairs[*i].1))) {
            let mut work = 0;
            let depth = uncached(&g, |fresh| fresh.depth(i, &frames, &mut work, usize::MAX, None)).unwrap();
            assert_eq!((depth.lower, depth.upper, work), (0.0, 0.0, 0), "pair {i} at step {step}, {value}");
            apart += 1;
        }
        let (mut new_work, mut old_work) = (start, start);
        let new = depth_bits(g.depths(&s, &mut new_work, budget, None));
        let old = depth_bits(uncached(&g, |fresh| fresh.depths(&s, &mut old_work, budget, None)));
        same(&new, &old, &format!("depths at step {step}, {value}, budget {budget}"));
        assert_eq!(new_work, old_work, "depths work at step {step}");
    }
    // The draw ran budgets out and found pairs passing into each other.
    assert!(errors > 0 && hits_found > 0, "{errors} errors, {hits_found} hits");
    assert!(apart > 0, "no pair was passed over");
    assert!(measured() < ref_measured(), "{} against {}", measured(), ref_measured());
}

/// Frames that leave a pair as it stood are answered from the last measure. Changed frames give
/// the same answer or refusal as a fresh query, including on malformed transforms.
#[test]
fn only_frames_that_leave_a_pair_as_it_stood_reuse_a_measure() {
    let (s, g) = rig();
    let clean = g.frames(&s).unwrap();
    let post = g.bodies.iter().position(|b| b.path.last() == Some(&occurrence(&s, "Post"))).unwrap();
    let with = |i: usize, f: &dyn Fn(&mut Mat)| {
        let mut frames = clean.clone();
        if let Some(m) = frames.get_mut(i) {
            f(m);
        }
        frames
    };
    // A non-finite homogeneous coordinate is refused by the exact transform.
    let bad_frame = clean
        .iter()
        .map(|m| {
            let mut m = *m;
            m[3][3] = f64::NAN;
            m
        })
        .collect::<Vec<_>>();
    // (frames, whether every pair is answered from the measure before)
    let cases: Vec<(&str, Vec<Mat>, bool)> = vec![
        ("clean", clean.clone(), false),
        ("clean again", clean.clone(), true),
        ("bad frame", bad_frame.clone(), false),
        ("bad frame again", bad_frame, false),
        ("clean once more", clean.clone(), true),
        ("-0", with(post, &|m: &mut Mat| m[0][1] = if m[0][1].to_bits() == 0 { -0.0 } else { m[0][1] }), false),
        ("1e300", with(post, &|m: &mut Mat| m[3][0] += 1e300), false),
        ("+inf", with(post, &|m: &mut Mat| m[3][2] = f64::INFINITY), false),
        ("-inf", with(post, &|m: &mut Mat| m[3][1] = f64::NEG_INFINITY), false),
        ("NaN", with(post, &|m: &mut Mat| m[3][0] = f64::NAN), false),
        ("NaN again", with(post, &|m: &mut Mat| m[3][0] = f64::NAN), false),
    ];
    for (what, frames, reused) in cases {
        let (before, ref_before) = (measured(), ref_measured());
        for i in 0..g.pairs.len() {
            let (mut new_work, mut old_work) = (0, 0);
            let new = g.depth(i, &frames, &mut new_work, usize::MAX, None).map(bracket_bits);
            let old = uncached(&g, |fresh| fresh.depth(i, &frames, &mut old_work, usize::MAX, None)).map(bracket_bits);
            same(&new, &old, &format!("{what}: pair {i}"));
            assert_eq!(new_work, old_work, "{what}: pair {i}");
        }
        let (new, old) = (measured() - before, ref_measured() - ref_before);
        if reused {
            assert_eq!(new, 0, "{what}: measured again");
        } else if what.starts_with("clean") || what.starts_with("bad frame") {
            assert_eq!(new, old, "{what}");
        } else {
            assert!(new <= old, "{what}: {new} against {old}");
        }
        if what == "clean" {
            // The plate with the post and with the stop.
            assert_eq!(old, 2, "{what}");
        }
    }
}

/// A comb of three posts, two bodies apiece, and a rake whose three teeth a slider takes along x past
/// and through them, two more teeth beside it, a plate under all: several pairs to measure at every
/// position, some of the same two members, some of them hits.
fn comb() -> (Session, ContactGeometry) {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([0.0, 0.0, -10.0], [200.0, 100.0, 0.0], "new")]);
    let post = |k: f64, z: f64| block([20.0 + 60.0 * k, 40.0, z], [30.0 + 60.0 * k, 50.0, z + 10.0], "new");
    part(&mut s, "Comb", &[post(0.0, -1.0), post(1.0, -1.0), post(2.0, -1.0), post(0.0, 12.0), post(1.0, 12.0), post(2.0, 12.0)]);
    for name in ["Base", "Comb"] {
        let o = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
    }
    // The teeth reach round the posts' boxes: an L whose box holds the post it passes.
    let tooth = |k: f64| {
        [
            block([22.0 + 55.0 * k, 30.0, 2.0], [26.0 + 55.0 * k, 52.0, 6.0], "new"),
            block([22.0 + 55.0 * k, 30.0, 6.0], [26.0 + 55.0 * k, 34.0, 20.0], "join"),
        ]
    };
    part(&mut s, "Rake", &[tooth(0.0), tooth(1.0), tooth(2.0)].concat());
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Rake", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Comb", "Rake"]}));
    let g = ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    (s, g)
}

/// Pairs measured on several threads give what measuring them one after another gives, to the bit: the
/// hits and their depths, the work counted, and the budget running out at the same pair.
#[test]
fn pairs_measured_at_once_answer_as_one_by_one() {
    let (mut s, g) = comb();
    let one_by_one = |s: &Session, work: &mut usize, budget: usize, all: bool| {
        super::ONE_BY_ONE.with(|c| c.set(true));
        let answer = hit_bits(uncached(&g, |fresh| fresh.hits(s, work, budget, all)));
        super::ONE_BY_ONE.with(|c| c.set(false));
        answer
    };
    let ahead = || super::AHEAD.with(Cell::get);
    let mut rng = Lcg(45_037);
    let (mut errors, mut hits_found) = (0, 0);
    for step in 0..60 {
        drive(&mut s, json!((rng.draw() % 400) as f64 / 10.0 - 20.0));
        // What the whole check takes, so that some budgets run out at each of its pairs.
        let mut whole = 0;
        one_by_one(&s, &mut whole, usize::MAX, true).unwrap();
        let budget = if rng.draw().is_multiple_of(3) { usize::MAX } else { (rng.draw() as usize) % (whole + whole / 4 + 1) };
        let all = !rng.draw().is_multiple_of(4);
        let (mut new_work, mut old_work) = (0, 0);
        let before = ahead();
        let new = hit_bits(uncached(&g, |fresh| fresh.hits(&s, &mut new_work, budget, all)));
        assert!(all || ahead() == before, "the first hit alone is asked for: nothing is measured ahead");
        let old = one_by_one(&s, &mut old_work, budget, all);
        same(&new, &old, &format!("step {step}, budget {budget} of {whole}, all {all}"));
        assert_eq!(new_work, old_work, "work at step {step}");
        errors += usize::from(new.is_err());
        hits_found += new.as_ref().map_or(0, |(hits, _)| hits.len());
        // The geometry that keeps what it measured answers the same.
        let (mut kept_work, mut old_work) = (0, 0);
        let kept = hit_bits(g.hits(&s, &mut kept_work, usize::MAX, true));
        same(&kept, &one_by_one(&s, &mut old_work, usize::MAX, true), &format!("kept, step {step}"));
        assert_eq!(kept_work, old_work, "kept work at step {step}");
    }
    assert!(errors > 5 && hits_found > 5, "{errors} errors, {hits_found} hits");
    assert!(ahead() > 60, "{} measured ahead", ahead());
}

/// Two holed covers side by side and a paddle of two blocks on a hinge, one under each: two pairs that a
/// short depth search leaves open at the same position.
fn two_holed_covers() -> (Session, ContactGeometry) {
    let mut s = Session::default();
    let hole =
        |x: f64, y: f64, z: f64| ("solid.cylinder", json!({"base": [x, y, z], "axis": [0, 1, 0], "radius": 1.5, "height": 5, "operation": "cut"}));
    for (name, z) in [("Left", 0.0), ("Right", 40.0)] {
        part(&mut s, name, &[block([5.0, 0.0, z], [65.0, 3.0, z + 30.0], "new"), hole(33.0, -1.0, z + 8.0), hole(33.0, -1.0, z + 22.0)]);
    }
    let blade = |z: f64| [block([-3.0, -3.0, z], [65.0, 0.0, z + 30.0], "new"), hole(33.4, -4.0, z + 8.0), hole(33.4, -4.0, z + 22.0)];
    part(&mut s, "Paddle", &[blade(0.0), blade(40.0)].concat());
    let at = json!({"occurrence": 0, "point": [0, -1.5, 0], "z": [0, 0, -1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Paddle", "at": at, "name": "Joint"}));
    let members = ["Left", "Right", "Paddle"].map(|name| occurrence(&s, name)).to_vec();
    let g = ContactGeometry::of_sets(&s, &[members]).unwrap();
    (s, g)
}

/// Pairs a short search leaves open are searched, intersected and, where they share volume, searched in
/// full on several threads as they are one after another: the same hits and work, no search or
/// intersection more, and the budget running out at the same pair.
#[test]
fn pairs_left_open_at_once_answer_as_one_by_one() {
    use crate::cmd::motion::contact_sweep::counts;

    let (mut s, g) = two_holed_covers();
    let asked = |s: &Session, budget: usize, one_by_one: bool| {
        super::ONE_BY_ONE.with(|c| c.set(one_by_one));
        counts::take_depth_work();
        counts::take_intersected();
        let mut work = 0;
        let hits = hit_bits(uncached(&g, |fresh| fresh.hits(s, &mut work, budget, true)));
        super::ONE_BY_ONE.with(|c| c.set(false));
        (hits, work, (counts::take_depth_work(), counts::take_intersected()))
    };
    let (mut errors, mut found, mut clear) = (0, 0, 0);
    for degrees in [-0.5, -0.3, 0.0, 0.5, 1.0, 3.0, 8.0] {
        drive(&mut s, json!(degrees));
        let old = asked(&s, usize::MAX, true);
        let before = super::AHEAD.with(Cell::get);
        let new = asked(&s, usize::MAX, false);
        same(&new.0, &old.0, &format!("{degrees}"));
        assert_eq!((new.1, new.2), (old.1, old.2), "work, and what was searched and intersected, at {degrees}");
        let hits = new.0.as_ref().map_or(0, |(hits, _)| hits.len());
        if new.2.1 == 2 {
            assert_eq!(super::AHEAD.with(Cell::get), before + 2, "both measured ahead at {degrees}");
            (found, clear) = (found + hits, clear + usize::from(hits == 0));
        }
        for part in 0..=8 {
            let budget = old.1 * part / 8;
            let (old, new) = (asked(&s, budget, true), asked(&s, budget, false));
            same(&new.0, &old.0, &format!("{degrees}, budget {budget}"));
            assert_eq!(new.1, old.1, "work at {degrees}, budget {budget}");
            errors += usize::from(new.0.is_err());
        }
    }
    assert!(found > 1 && clear > 1 && errors > 5, "{found} hits, {clear} clear, {errors} errors");
}

/// The pairs of a position really are measured at the same time, where there is more than one core: the
/// first waits until another is under way.
#[test]
fn pairs_are_measured_at_the_same_time() {
    if std::thread::available_parallelism().map_or(1, usize::from) < 2 {
        return;
    }
    let (mut s, g) = comb();
    let mut met = 0;
    for value in [-15, -5, 0, 5, 15] {
        drive(&mut s, json!(value));
        let meeting = std::sync::Arc::new(super::Meeting::default());
        super::MEETING.with(|m| m.replace(Some(meeting.clone())));
        uncached(&g, |fresh| fresh.hits(&s, &mut 0, usize::MAX, true)).unwrap();
        super::MEETING.with(|m| m.replace(None));
        assert!(!meeting.alone.load(std::sync::atomic::Ordering::Relaxed), "one at a time at {value}");
        met += usize::from(*meeting.came.lock().unwrap() > 1);
    }
    assert!(met > 0, "no position had two pairs to measure");
}

/// A budget that runs out at a pair held still runs out there as before, though the pair is not
/// measured again: its work is counted all the same.
#[test]
fn a_still_pair_counts_its_work_against_the_budget() {
    let (s, g) = rig();
    let (mut work, mut old_work) = (0, 0);
    g.hits(&s, &mut work, usize::MAX, true).unwrap();
    uncached(&g, |fresh| fresh.hits(&s, &mut old_work, usize::MAX, true)).unwrap();
    assert!(work > 0 && work == old_work);
    let before = measured();
    for budget in [work - 1, work, work / 2] {
        let (mut new_work, mut old_work) = (0, 0);
        let new = hit_bits(g.hits(&s, &mut new_work, budget, true));
        let old = hit_bits(uncached(&g, |fresh| fresh.hits(&s, &mut old_work, budget, true)));
        same(&new, &old, &format!("budget {budget}"));
        assert_eq!(new_work, old_work);
        assert_eq!(new.is_err(), budget < work, "budget {budget}");
    }
    assert_eq!(measured(), before, "nothing measured again");
}

/// What a check of a geometry measures is its own: one made apart from it measures anew.
#[test]
fn another_geometry_measures_anew() {
    let (s, g) = rig();
    g.hits(&s, &mut 0, usize::MAX, true).unwrap();
    let before = measured();
    let taken = g.only(0);
    let other = ContactGeometry::new(&s).unwrap();
    g.hits(&s, &mut 0, usize::MAX, true).unwrap();
    assert_eq!(measured(), before);
    other.hits(&s, &mut 0, usize::MAX, true).unwrap();
    assert_eq!(measured(), before + 2);
    let (mut new_work, mut old_work) = (0, 0);
    same(
        &depth_bits(taken.depths(&s, &mut new_work, usize::MAX, None)),
        &depth_bits(uncached(&taken, |fresh| fresh.depths(&s, &mut old_work, usize::MAX, None))),
        "one pair",
    );
    assert_eq!(new_work, old_work);
}

/// The count the change exists for: a slider driven 40 times beside a plate with a post and a stop
/// in it measures the two pairs held still once, not 40 times.
#[test]
fn still_pairs_are_measured_once_over_a_drive() {
    let (mut s, g) = rig();
    let steps: u32 = 40;
    for k in 0..steps {
        drive(&mut s, json!(f64::from(k) * 0.25));
        let (mut new_work, mut old_work) = (0, 0);
        let new = hit_bits(g.hits(&s, &mut new_work, usize::MAX, true));
        let old = hit_bits(uncached(&g, |fresh| fresh.hits(&s, &mut old_work, usize::MAX, true)));
        same(&new, &old, &format!("step {k}"));
        assert_eq!(new_work, old_work);
        assert_eq!(new.map(|(hits, _)| hits.len()).ok(), Some(2), "step {k}: the post and the stop in the plate");
    }
    assert_eq!(ref_measured(), 2 * steps as usize);
    assert_eq!(measured(), 2);
    assert!(measured() * 10 <= ref_measured());
}

/// A plate with a post standing 5 deep in it, carried round by a hinge: the pair moves in
/// the world at every step and never against itself, so it is measured and intersected once, with
/// the answers of a fresh check. Lifted out along the post by a slider, it is measured at every step.
#[test]
fn a_pair_carried_together_is_measured_once() {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([-100.0, -100.0, -20.0], [100.0, 100.0, -10.0], "new")]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base", "grounded": true}));
    part(&mut s, "Table", &[block([20.0, -20.0, 0.0], [60.0, 20.0, 10.0], "new")]);
    part(&mut s, "Post", &[block([35.0, -5.0, 5.0], [45.0, 5.0, 25.0], "new")]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base", "b": "Table", "at": at, "name": "Turn"}));
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": "Table", "b": "Post", "at": at, "name": "Lift"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Table", "Post"]}));
    let g = ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    let volumes = Cell::new(0);
    let counted = || volumes.set(volumes.get() + super::counts::take_intersected());
    // The post, 10 mm square, stands `deep` mm in the table. The work of the answer, and of a fresh one.
    let check = |s: &Session, deep: f64, what: &str| {
        let (mut work, mut fresh_work) = (0, 0);
        super::counts::take_intersected();
        let new = g.hits(s, &mut work, usize::MAX, true).unwrap();
        counted();
        let old = uncached(&g, |fresh| fresh.hits(s, &mut fresh_work, usize::MAX, true)).unwrap();
        super::counts::take_intersected();
        assert_eq!((new.0.len(), new.1), (1, true), "{what}");
        assert_eq!((old.0.len(), old.1), (1, true), "{what}, fresh");
        for found in [&new.0[0], &old.0[0]] {
            assert!((found.2 - deep).abs() < 0.05, "{what}: {} mm deep, not {deep}", found.2);
        }
        assert!((g.pair_volume(0, &s.doc, &mut 9).unwrap() - 100.0 * deep).abs() < 1e-6, "{what}");
        counted();
        (work, fresh_work)
    };
    let depths = measured();
    let (first, fresh) = check(&s, 5.0, "at the start");
    assert!(first > 0 && first == fresh, "{first} and {fresh}");
    for k in 1..12 {
        run(&mut s, "joint.drive", json!({"joint": "Turn", "value": format!("{} deg", 17 * k)}));
        assert_eq!(check(&s, 5.0, &format!("turned {k} times")).0, first, "the work of the first measure, turned {k} times");
    }
    assert_eq!((measured() - depths, volumes.take()), (1, 1), "carried");
    let depths = measured();
    for lift in [1.0, 2.0, 3.0] {
        run(&mut s, "joint.drive", json!({"joint": "Lift", "value": lift}));
        let (work, fresh) = check(&s, 5.0 - lift, &format!("lifted {lift}"));
        assert_eq!(work, fresh, "lifted {lift}");
    }
    assert_eq!((measured() - depths, volumes.take()), (3, 3), "lifted");
}

/// The same for a pair a short search leaves open, which shares no volume: the paddle off its cover, both
/// turned together. It is searched and intersected once, for the work of a fresh check.
#[test]
fn an_open_pair_carried_together_is_searched_once() {
    use crate::cmd::motion::contact_sweep::counts;

    let mut s = holed_paddle_under_a_holed_cover(0.0);
    drive(&mut s, json!(8.0));
    let g = ContactGeometry::of_sets(&s, &[vec![occurrence(&s, "Cover"), occurrence(&s, "Paddle")]]).unwrap();
    let clear = |g: &ContactGeometry, s: &Session| {
        let mut work = 0;
        assert!(g.hits(s, &mut work, usize::MAX, true).unwrap().0.is_empty());
        work
    };
    counts::take_depth_work();
    counts::take_intersected();
    let first = clear(&g, &s);
    assert!(counts::take_depth_work() > 0 && counts::take_intersected() == 1);
    for deg in [3.0_f64, 40.0, 200.0] {
        let turn = solidcraft_kernel::affine::rotation([5.0, -7.0, 2.0], [1.0, 2.0, 3.0], deg.to_radians()).unwrap();
        for o in &mut s.doc_mut().occurrences {
            o.transform = mat_mul(&turn, &o.transform);
        }
        assert_eq!((clear(&g, &s), counts::take_depth_work(), counts::take_intersected()), (first, 0, 0), "{deg}");
    }
}

/// `joint.sweep` takes the depth of a pair touching at its start from the same place: a post in a pocket of
/// the table that carries it is searched no more in nine samples than in three.
#[test]
fn a_sweep_measures_a_pair_carried_together_once() {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([-100.0, -100.0, -20.0], [100.0, 100.0, -10.0], "new")]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base", "grounded": true}));
    let pocket = block([35.0, -5.0, 5.0], [45.0, 5.0, 10.0], "cut");
    part(&mut s, "Table", &[block([20.0, -20.0, 0.0], [60.0, 20.0, 10.0], "new"), pocket]);
    part(&mut s, "Post", &[block([35.0, -5.0, 5.0], [45.0, 5.0, 25.0], "new")]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base", "b": "Table", "at": at, "name": "Turn"}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Table", "b": "Post", "name": "Held"}));
    let mut swept = |step: f64, samples: usize| {
        super::counts::take_depth_work();
        let r = run(&mut s, "joint.sweep", json!({"joint": "Turn", "from": 0, "to": 80, "step": step}));
        assert_eq!((r["samples"].as_array().map(Vec::len), &r["stopped_at"]), (Some(samples), &Value::Null), "{r}");
        assert_eq!(r["touching_at_start"].as_array().map(Vec::len), Some(1), "{r}");
        super::counts::take_depth_work()
    };
    let few = swept(40.0, 3);
    assert!(few > 0);
    assert_eq!(swept(10.0, 9), few);
}

/// Two blocks 1 mm apart on a turning table: turned by 45 degrees their boxes overlap and the pair is
/// measured, along the axes the boxes tell it. That takes no work, whatever the measure did, and does
/// not lose the measure.
#[test]
fn a_carried_pair_is_charged_nothing_where_its_boxes_tell_it() {
    let mut s = Session::default();
    part(&mut s, "Base", &[block([-100.0, -100.0, -20.0], [100.0, 100.0, -10.0], "new")]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base", "grounded": true}));
    part(&mut s, "Left", &[block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0], "new")]);
    part(&mut s, "Right", &[block([11.0, 0.0, 0.0], [21.0, 10.0, 10.0], "new")]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base", "b": "Left", "at": at, "name": "Turn"}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Left", "b": "Right", "name": "Held"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Left", "Right"]}));
    let g = ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    let before = measured();
    let mut works = Vec::new();
    for deg in [0, 45, 0, 45, 0] {
        run(&mut s, "joint.drive", json!({"joint": "Turn", "value": format!("{deg} deg")}));
        let (mut work, mut fresh_work) = (0, 0);
        assert!(g.hits(&s, &mut work, usize::MAX, true).unwrap().0.is_empty(), "{deg}");
        uncached(&g, |fresh| fresh.hits(&s, &mut fresh_work, usize::MAX, true)).unwrap();
        assert_eq!(work, fresh_work, "{deg}");
        // With no work left, it is refused only where a fresh one is.
        assert_eq!(g.hits(&s, &mut 0, 0, true).is_ok(), deg == 0, "{deg}");
        works.push(work);
    }
    assert!(works[1] > 0);
    assert_eq!(works, [0, works[1], 0, works[1], 0]);
    assert_eq!(measured() - before, 1);
}

/// Two frames count as carried together only for one rigid motion of both, never for a stretch, a
/// move of one alone, a turn that moves what is far from the origin, or a number that is not finite.
#[test]
fn only_one_rigid_motion_of_both_carries_a_pair() {
    let turn = |deg: f64, at: [f64; 3]| solidcraft_kernel::affine::rotation(at, [1.0, 2.0, 3.0], deg.to_radians()).unwrap();
    let (a, b) = (turn(20.0, [5.0, 0.0, 0.0]), turn(-70.0, [0.0, 300.0, 9.0]));
    let by = |m: &Mat| (mat_mul(m, &a), mat_mul(m, &b));
    let cube = |at: f64| Aabb3 { min: Vec3::new(at, 0.0, 0.0), max: Vec3::new(at + 10.0, 10.0, 10.0) };
    let near = cube(0.0);
    let carried = |to: &(Mat, Mat)| super::carried_together((&a, &b), (&to.0, &to.1), &near);
    assert!(carried(&(a, b)));
    assert!(carried(&by(&turn(133.0, [400.0, -20.0, 7.0]))));
    let mut stretch = IDENTITY;
    stretch[0][0] = 1.5;
    assert!(!carried(&by(&stretch)));
    let mut off = b;
    off[3][0] += 1e-6;
    assert!(!carried(&(a, off)));
    // 5e-10 of a radian: 5e-9 mm at 10 mm from the origin, 0.05 mm at 1e8 mm.
    let turned = mat_mul(&b, &solidcraft_kernel::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], 5e-10).unwrap());
    assert!(carried(&(a, turned)));
    assert!(!super::carried_together((&a, &b), (&a, &turned), &cube(1e8)));
    for bad in [f64::NAN, f64::INFINITY, 1e300] {
        let mut m = b;
        m[3][1] = bad;
        assert!(!carried(&(a, m)), "{bad}");
        assert!(!super::carried_together((&a, &m), (&by(&turn(9.0, [0.0; 3])).0, &m), &near), "{bad}");
    }
}

// ---- Pair gaps ----

#[test]
fn curved_pair_gap_uses_the_solid_boundaries_at_the_cutoff() {
    let mut s = Session::default();
    for (name, center) in [("A", [0, 0, 0]), ("B", [15, 20, 0])] {
        part(&mut s, name, &[("solid.sphere", json!({"radius": 10, "center": center}))]);
    }
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    let geometry = ContactGeometry::new(&s).unwrap();
    assert_eq!(geometry.bodies.len(), 2);
    for cached in &geometry.bodies {
        assert_eq!(cached.body.face_count(), 1);
        assert_eq!(cached.body.edge_count(), 1);
        assert_eq!(cached.body.vertex_count(), 2);
        assert_eq!(cached.body.shell_count(), 1);
    }

    // The centres are 25 mm apart by the 15-20-25 right triangle.
    // The two radii leave 5 mm along the line of centres.
    let gap = 5.0;
    let margin = 1e-5;
    let mut work = GapWork::new(usize::MAX);
    let measured = geometry.gaps_within(&s, f64::INFINITY, &mut work).unwrap();
    assert_eq!(measured.len(), 1);
    assert!((measured[0].mm - gap).abs() <= margin, "distance {}", measured[0].mm);
    // The gap is between a point on each sphere, not on its triangles.
    let on_the_spheres = |m: &super::Gap| {
        let (a, b) = match (m.a.1.as_str(), m.b.1.as_str()) {
            ("A:1", "B:1") => m.at,
            ("B:1", "A:1") => (m.at.1, m.at.0),
            names => panic!("unexpected pair {names:?}"),
        };
        assert!((a.dist(b) - m.mm).abs() <= 1e-8, "{a:?} to {b:?}: {}", m.mm);
        assert!((a.len() - 10.0).abs() <= 1e-8, "point on A: {a:?}");
        assert!((b.dist(Vec3::new(15.0, 20.0, 0.0)) - 10.0).abs() <= 1e-8, "point on B: {b:?}");
    };
    on_the_spheres(&measured[0]);
    let below = geometry.gaps_within(&s, gap - margin, &mut work).unwrap();
    assert!(below.is_empty(), "the gap is outside the lower cutoff");
    let above = geometry.gaps_within(&s, gap + margin, &mut work).unwrap();
    assert_eq!(above.len(), 1, "the gap is inside the upper cutoff");

    // Settling for the wider tolerance at once, the gap is as near as it states and still between
    // the solids.
    let mut work = GapWork { solid_polls: 0, ..GapWork::new(usize::MAX) };
    let settled = geometry.gaps_within(&s, gap + 1.0, &mut work).unwrap();
    assert_eq!(settled.len(), 1);
    let error = (settled[0].mm - gap).abs();
    assert!(error <= work.accuracy.error, "{error} vs {}", work.accuracy.error);
    on_the_spheres(&settled[0]);
    assert!(geometry.gaps_within(&s, gap - 1.0, &mut work).unwrap().is_empty());
}

#[test]
fn gaps_on_driven_boxes_respect_the_cutoff_and_work_limit() {
    let (mut s, geometry) = rig();
    // Turn the plate and posts into a table of exact gap values. Both posts
    // intersect the plate, while the slider is always 2 mm above the plate.
    let precision = geometry.gap_precision();
    for travel in [-40.0_f64, -35.0, -30.0, -15.0, 0.0, 25.0, 40.0, 45.0] {
        drive(&mut s, json!(travel));
        let slider_to = |lo: f64, hi: f64| (lo - (45.0 + travel)).max(35.0 + travel - hi).max(0.0);
        let expected = [
            (["Base:1", "Post:1"], 0.0),
            (["Base:1", "Slider:1"], 2.0),
            (["Base:1", "Stop:1"], 0.0),
            (["Post:1", "Slider:1"], slider_to(10.0, 20.0)),
            (["Post:1", "Stop:1"], 50.0),
            (["Slider:1", "Stop:1"], slider_to(70.0, 80.0)),
        ];
        for cutoff in [0.001, 2.0, f64::INFINITY] {
            let gaps = geometry.gaps_within(&s, cutoff, &mut GapWork::new(usize::MAX)).unwrap();
            assert_eq!(gaps.len(), expected.iter().filter(|(_, mm)| *mm <= cutoff).count(), "{travel}, cutoff {cutoff}");
            assert!(gaps.windows(2).all(|pair| pair[0].mm <= pair[1].mm));
            let mut seen = std::collections::BTreeSet::new();
            for gap in gaps {
                let mut names = [gap.a.1.as_str(), gap.b.1.as_str()];
                names.sort_unstable();
                assert!(seen.insert(names.map(str::to_owned)), "duplicate body pair {names:?}");
                let (_, mm) = expected.iter().find(|(pair, _)| *pair == names).expect("known body pair");
                assert!(*mm <= cutoff && (gap.mm - mm).abs() <= precision, "{travel}, cutoff {cutoff}, {names:?}: {} vs {mm}", gap.mm);
            }
        }
    }

    match geometry.gaps_within(&s, f64::INFINITY, &mut GapWork::new(0)) {
        Err(e) => assert_eq!(super::ran_out(&e), Some("work")),
        Ok(_) => panic!("a gap search needs kernel work"),
    }
}

#[test]
fn a_proved_contact_survives_an_undecided_later_pair() {
    let (s, geometry) = rig();
    let cutoff = 100.0;
    let mut first = GapWork { solid_polls: 0, ..GapWork::new(usize::MAX) };
    assert_eq!(geometry.only(0).gaps_within(&s, cutoff, &mut first).unwrap().len(), 1);
    assert!(first.spent > 0);
    let limited = || GapWork { solid_polls: 0, ..GapWork::new(first.spent) };
    let error = geometry.gaps_within(&s, cutoff, &mut limited()).err().unwrap();
    assert_eq!(super::ran_out(&error), Some("work"));
    assert!(geometry.contact_gap(&s, cutoff, &mut limited()).unwrap().is_some());
}

#[test]
fn gaps_and_depth_use_only_solids_after_contact_setup() {
    let s = slider();
    let mut geometry = ContactGeometry::new(&s).unwrap();
    for cached in &mut geometry.bodies {
        cached.mesh = std::sync::Arc::new(Mesh::default());
    }
    let mut work = GapWork::new(0);
    assert!(geometry.gaps_within(&s, 1e-3, &mut work).unwrap().is_empty());
    assert_eq!(work.spent, 0, "apart: no mesh distance work");
    let (hits, complete) = geometry.hits(&s, &mut 0, usize::MAX, true).unwrap();
    assert!(hits.is_empty() && complete);
    let depths = geometry.depths(&s, &mut 0, usize::MAX, None).unwrap();
    assert_eq!(depths.len(), 1);
    assert!(depths.iter().all(|d| d.upper <= d.tolerance));
    assert_eq!(geometry.gaps_within(&s, f64::INFINITY, &mut GapWork::new(usize::MAX)).unwrap().len(), 1);
}

#[test]
fn a_body_inside_another_has_zero_solid_gap() {
    let mut s = Session::default();
    part(&mut s, "A", &[block([0.0; 3], [10.0; 3], "new")]);
    part(&mut s, "B", &[block([3.0; 3], [7.0; 3], "new")]);
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    let geometry = ContactGeometry::new(&s).unwrap();
    // The boundaries are 3 mm apart, but the smaller solid is entirely in the
    // larger one. Their material distance is zero, even at a cutoff of zero.
    let gaps = geometry.gaps_within(&s, 0.0, &mut GapWork::new(usize::MAX)).unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].mm, 0.0);
    assert_eq!(gaps[0].at.0, gaps[0].at.1);
    let point = gaps[0].at.0;
    assert!([point.x, point.y, point.z].into_iter().all(|coordinate| (3.0..=7.0).contains(&coordinate)), "{point:?}");
}

// ---- Bench ----

/// `cargo test -p solidcraft-engine --lib cmd::motion::contact_sweep::tests::bench_still_pairs -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints the measures before and after"]
fn bench_still_pairs() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let scenarios: [(&str, Vec<f64>); 2] = [
        ("slider held clear, 200 steps", (0..200_u32).map(|k| f64::from(k) * 0.05).collect()),
        ("slider through post and stop, 200 steps", (0..200_u32).map(|k| -40.0 + f64::from(k) * 0.425).collect()),
    ];
    for (name, values) in scenarios {
        let (mut s, g) = rig();
        let (mut old_time, mut new_time) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        for v in values {
            drive(&mut s, json!(v));
            let t = std::time::Instant::now();
            let old = hit_bits(uncached(&g, |fresh| fresh.hits(&s, &mut 0, usize::MAX, true)));
            old_time += t.elapsed();
            let t = std::time::Instant::now();
            let new = hit_bits(g.hits(&s, &mut 0, usize::MAX, true));
            new_time += t.elapsed();
            same(&new, &old, name);
        }
        let (before, after) = (ref_measured(), measured());
        REF_MEASURED.with(|c| c.set(0));
        MEASURED.with(|c| c.set(0));
        println!("| {name}: pairs measured | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
        println!("| {name}: time (indicative) | {old_time:?} | {new_time:?} | {:.1}x |", old_time.as_secs_f64() / new_time.as_secs_f64().max(1e-9));
    }
}

/// A wall whose face is at x = 15, and a prism 5 thick on a slider along x: its back at x = 0, and its
/// nose a spline through (5, -5), (10, 0) and (5, 5), so by symmetry furthest out at (10, 0) and 5 from
/// the wall. Where `at` is given, the prism is first driven there, before the contact set is made.
fn spline_nose(s: &mut Session, at: Option<f64>) {
    part(s, "Wall", &[("solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [15, -10, 0]}))]);
    let sketch = [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.line", json!({"points": [[5, 5], [0, 5], [0, -5], [5, -5]]})),
        ("sketch.spline.fit_point", json!({"points": [[5, -5], [10, 0], [5, 5]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 5})),
    ];
    part(s, "Nose", &sketch);
    let joint = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Nose", "at": joint, "name": "Joint"}));
    if let Some(at) = at {
        run(s, "joint.drive", json!({"joint": "Joint", "value": at}));
    }
    run(s, "contact.create", json!({"occurrences": ["Wall", "Nose"]}));
}

/// The spline nose slid at the wall is decided on outlines, and comes to rest short of its touch at 5
/// by no more than the band its curve is held in and the outlines' stand-off, never past it: from far,
/// from 5 micrometres short and from a tenth of one. Driven back, it goes freely.
#[test]
fn a_spline_nose_stops_on_its_outlines_just_short_of_its_touch() {
    let mut s = Session::default();
    spline_nose(&mut s, None);
    assert_eq!(flat_pairs(&s), 1);
    for from in [0.0, 4.995, 4.9999] {
        assert!(!drive(&mut s, json!(from)).1, "{from}");
        for _ in 0..2 {
            let (value, stopped) = drive(&mut s, json!(10));
            assert!(stopped && value <= 5.0 && value > 5.0 - 1e-4, "from {from}: {value}");
        }
        let (value, stopped) = drive(&mut s, json!(1));
        assert!(!stopped && (value - 1.0).abs() < 1e-9, "from {from}: {value}");
    }
}

/// A nose through five points that the kernel's section traces in short pieces, too far off the wall to be
/// its trace, slid at the corner of a block: read from its caps, it is decided on outlines like any other
/// and comes to rest just short of its touch.
#[test]
fn a_spline_nose_whose_section_is_traced_stops_on_its_outlines_just_short_of_its_touch() {
    let mut s = Session::default();
    let points = [[6.219763, -8.313435], [8.822337, -2.942969], [9.937726, 1.912027], [8.450541, 4.539123], [6.219763, 8.313435]];
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 30.374426, "height": 5, "corner": [17.202857, -30.374426, -1]}))]);
    let sketch = [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.line", json!({"points": [points[4], [0, 8.313435], [0, -8.313435], points[0]]})),
        ("sketch.spline.fit_point", json!({"points": points})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 5})),
    ];
    part(&mut s, "Nose", &sketch);
    let joint = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Nose", "at": joint, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Wall", "Nose"]}));
    assert_eq!(flat_pairs(&s), 1);
    // The nose widens up to the block's corner at y = 0 and past it: it touches where it passes y = 0,
    // on its second span.
    let spans = solidcraft_kernel::curves::fit_beziers(&points.map(|[x, y]| cad_values::Vec2::new(x, y)), false).unwrap();
    let at = |[a, b, c, d]: [f64; 4], t: f64| {
        let u = 1.0 - t;
        u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..60 {
        let t = 0.5 * (lo + hi);
        if at(spans[1].map(|p| p.y), t) < 0.0 { lo = t } else { hi = t }
    }
    let touch = 17.202857 - at(spans[1].map(|p| p.x), lo);
    let (value, stopped) = drive(&mut s, json!(19.265131));
    assert!(stopped && value <= touch && value > touch - 1e-4, "{value} {touch}");
}

/// Placed nearer the wall than the band its curve is held in, where its outline that holds it already
/// meets the wall, the spline nose goes no further in (it may stay where it is), and is free to leave.
#[test]
fn a_spline_nose_started_within_its_band_of_the_wall_is_free_to_leave() {
    for short in [2e-6, 1e-5] {
        let mut s = Session::default();
        spline_nose(&mut s, Some(5.0 - short));
        let (value, _) = drive(&mut s, json!(10));
        assert!(value <= 5.0 && value >= 5.0 - short - 1e-12, "{short}: {value}");
        let (value, stopped) = drive(&mut s, json!(1));
        assert!(!stopped && (value - 1.0).abs() < 1e-9, "{short}: {value}");
    }
}

/// How many positions `joint.drive` of `joint` to `value` (mm or degrees) checks for contact, and its reply; and the even
/// count of [`super::ContactGeometry::samples_within`] for the same move (driven there with contact sets
/// off on a copy).
fn checks_of(s: &mut Session, joint: &str, value: f64) -> (usize, usize, Value) {
    let mut end = s.scratch();
    run(&mut end, "contact.enable_sets", json!({"enabled": false}));
    run(&mut end, "joint.drive", json!({"joint": joint, "value": value}));
    let (even, _) = super::ContactGeometry::new(s).unwrap().samples_within(s, &end.doc).unwrap();
    use crate::cmd::motion::contact_sweep::counts;
    counts::take_checked();
    let r = run(s, "joint.drive", json!({"joint": joint, "value": value}));
    (counts::take_checked(), even, r)
}

/// An arm 200 long turning fast about z toward a grounded foil 0.05 thick standing across its path at
/// x = 0 (y 150..190): the even count is some 33000 positions, past the budget, and a few positions
/// along the way would step over the foil. The drive spaces its positions by how far the arm moves
/// against the foil and how far it is from it: it stops on the foil, where the arm's leading face meets
/// its near face, and nothing passes into anything.
#[test]
fn a_fast_far_body_stops_on_a_thin_foil_few_positions_would_skip() {
    let mut s = Session::default();
    part(&mut s, "Foil", &[("solid.box", json!({"length": 0.05, "width": 40, "height": 10, "corner": [-0.025, 150, -5]}))]);
    part(&mut s, "Arm", &[("solid.box", json!({"length": 190, "width": 4, "height": 4, "corner": [10, -2, -2]}))]);
    for (name, grounded) in [("Foil", true), ("Arm", false)] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Foil", "Arm");
    let (checked, even, r) = checks_of(&mut s, "Joint", 115.0);
    assert!(even > super::MAX_SAMPLES, "the even count fits the budget: {even}");
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    // The arm's leading face (y = 2 on it) meets the foil's near edge (0.025, 150): 150 cos - 0.025 sin = 2.
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    let hand = (2.0 / 150_f64.det_hypot(0.025)).det_acos() - 0.025_f64.det_atan2(150.0);
    assert!((value - hand).abs() < 1e-3, "{} by hand {}", value.to_degrees(), hand.to_degrees());
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    assert!(checked < 200, "{checked} positions checked");
}

/// A box in a component of its own.
fn box_part(s: &mut Session, name: &str, corner: [f64; 3], size: [f64; 3]) {
    part(s, name, &[("solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2]}))]);
    run(s, "component.activate", json!({"component": 0}));
}

/// A component `name` of boxes, each a part of its own, held together by a rigid group.
fn group_of(s: &mut Session, name: &str, boxes: &[(&str, [f64; 3], [f64; 3])]) {
    run(s, "component.create", json!({"name": name}));
    for (part, corner, size) in boxes {
        run(s, "component.activate", json!({"component": name}));
        run(s, "component.create", json!({"name": part}));
        run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2]}));
    }
    run(s, "component.activate", json!({"component": 0}));
    let members: Vec<u64> = boxes.iter().map(|(part, ..)| occurrence(s, part)).collect();
    let component = s.doc.find_component(name).unwrap();
    s.doc_mut().assembly.rigid_groups.push(solidcraft_doc::joints::RigidGroup { id: component + 1_000_000, name: name.into(), component, members });
}

/// `b` joined to `a` by a `kind` joint about z through `at`.
fn joined(s: &mut Session, kind: &str, a: &str, b: &str, at: [f64; 3], name: &str) {
    let at = json!({"occurrence": 0, "point": at, "z": [0, 0, 1]});
    run(s, "joint.as_built", json!({"type": kind, "a": format!("{a}:1"), "b": format!("{b}:1"), "at": at, "name": name}));
}

const BASE: [[f64; 3]; 2] = [[-150.0, -150.0, -5.0], [300.0, 300.0, 5.0]];
const BAR: [[f64; 3]; 2] = [[-5.0, -5.0, 0.0], [70.0, 10.0, 8.0]];

/// A bar that turns about a hinge to the part `Base` that `base` makes and grounds, with every part in contact, and
/// what `more` adds to them.
fn bar_on(base: impl Fn(&mut Session), more: impl Fn(&mut Session)) -> Session {
    let mut s = Session::default();
    base(&mut s);
    box_part(&mut s, "Bar", BAR[0], BAR[1]);
    joined(&mut s, "revolute", "Base", "Bar", [0.0; 3], "Joint");
    more(&mut s);
    run(&mut s, "contact.enable_all", json!({}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    s
}

/// [`bar_on`] a grounded base `side` across that it lies on.
fn bar_on_a_base(side: f64, more: impl Fn(&mut Session)) -> Session {
    let base = |s: &mut Session| {
        box_part(s, "Base", [-side / 2.0, -side / 2.0, -5.0], [side, side, 5.0]);
        run(s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    };
    bar_on(base, more)
}

/// A bar on a base of its own 5 m away.
fn second_mechanism(s: &mut Session) {
    box_part(s, "Second base", [4850.0, -150.0, -5.0], [300.0, 300.0, 5.0]);
    box_part(s, "Second bar", [4995.0, -5.0, 0.0], [70.0, 10.0, 8.0]);
    run(s, "occurrence.ground", json!({"occurrence": "Second base:1", "grounded": true}));
    joined(s, "revolute", "Second base", "Second bar", [5000.0, 0.0, 0.0], "Second joint");
}

/// The bar turned 60 degrees by a drag of its end.
fn dragged(s: &mut Session) -> Value {
    run(s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 4], "point": [32.5, 56.291651, 4]}))
}

/// The bar of `far` turns 60 degrees and gets there, checked at as many positions as in the same design without
/// what is far away or large in it.
fn turns_as_without(far: Session) {
    let turn = |mut s: Session| {
        let (_, even, _) = checks_of(&mut s.scratch(), "Joint", 60.0);
        let r = dragged(&mut s);
        assert!(r["reached"].as_bool().unwrap() && r["error_mm"].as_f64().unwrap() < 1e-3 && r["stopped_by_budget"].is_null(), "{r}");
        even
    };
    let without = turn(bar_on_a_base(300.0, |_| ()));
    assert!(without > 60, "{without}");
    assert_eq!(turn(far), without);
}

/// A floor counts as far as the bar reaches along it: one 10 m across as much as one of 1 m, and little more than a
/// base just past the bar's end.
#[test]
fn a_large_floor_does_not_slow_a_drag() {
    let turn = |side: f64| {
        let mut s = bar_on_a_base(side, |_| ());
        let (_, even, _) = checks_of(&mut s.scratch(), "Joint", 60.0);
        let r = dragged(&mut s);
        assert!(r["reached"].as_bool().unwrap() && r["stopped_by_budget"].is_null(), "{r}");
        even
    };
    let (base, metre, floor) = (turn(300.0), turn(1000.0), turn(10_000.0));
    assert_eq!(floor, metre);
    assert!(base <= floor && floor <= base + base / 5, "{base} {floor}");
}

/// Of what stands still only the piece within reach of what moves counts, and nothing of what is further off.
#[test]
fn what_stands_still_counts_as_far_as_it_is_within_reach() {
    let block = |min: [f64; 3], max: [f64; 3]| Aabb3 { min: Vec3::from(min), max: Vec3::from(max) };
    let moving = block([0.0; 3], [30.0, 40.0, 0.0]);
    let near = |still: Aabb3| super::Reach::new(&[moving], &[still]).near;
    let inside = block([50.0, 0.0, 0.0], [60.0, 10.0, 20.0]);
    assert_eq!(near(inside), moving.union(&inside));
    assert_eq!(near(block([-5000.0, -5000.0, -10.0], [5000.0, 5000.0, 0.0])), block([-50.0, -50.0, -10.0], [80.0, 90.0, 0.0]));
    assert_eq!(near(block([81.0, 0.0, 0.0], [90.0, 10.0, 0.0])), moving);
}

#[test]
fn a_second_mechanism_far_away_does_not_slow_a_drag() {
    turns_as_without(bar_on_a_base(300.0, second_mechanism));
}

#[test]
fn a_far_part_on_a_rigid_joint_does_not_slow_a_drag() {
    turns_as_without(bar_on_a_base(300.0, |s| {
        box_part(s, "Far", [5000.0; 3], [10.0; 3]);
        joined(s, "rigid", "Base", "Far", [5000.0; 3], "Fixed");
    }));
}

/// The base and a part 5 m away in one grounded component, held together by its rigid group.
#[test]
fn a_far_part_in_a_rigid_group_with_the_base_does_not_slow_a_drag() {
    let s = bar_on(
        |s| {
            group_of(s, "Frame", &[("Base", BASE[0], BASE[1]), ("Far", [5000.0; 3], [10.0; 3])]);
            run(s, "occurrence.ground", json!({"occurrence": "Frame:1", "grounded": true}));
        },
        |_| (),
    );
    assert_eq!(s.doc.rigid_group_joints().len(), 2);
    turns_as_without(s);
}

/// A mirror image and a pattern's copy 5 m away turn as far as the bar they follow, about where they stand.
#[test]
fn a_copy_far_away_that_follows_the_bar_does_not_slow_a_drag() {
    turns_as_without(bar_on_a_base(300.0, |s| {
        run(s, "component.mirror", json!({"components": ["Bar"], "plane": {"origin": [2500, 0, 0], "normal": [1, 0, 0]}}));
    }));
    turns_as_without(bar_on_a_base(300.0, |s| {
        run(s, "solid.pattern.rectangular", json!({"components": ["Bar"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 5000}));
    }));
}

/// A bar and a part 200 mm out from its hinge in one component, held together by its rigid group: that part moves
/// with the bar, so its travel sets the spacing, and it stops the drive at the thin post in its way.
#[test]
fn a_part_in_a_rigid_group_with_the_bar_counts_as_moving() {
    let mut s = Session::default();
    box_part(&mut s, "Base", BASE[0], BASE[1]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    group_of(&mut s, "Pair", &[("Bar", BAR[0], BAR[1]), ("Tip", [200.0, -5.0, 0.0], [10.0, 10.0, 8.0])]);
    joined(&mut s, "revolute", "Base", "Bar", [0.0; 3], "Joint");
    box_part(&mut s, "Post", [-0.3, 195.0, 0.0], [0.6, 20.0, 8.0]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Post:1", "grounded": true}));
    run(&mut s, "contact.enable_all", json!({}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    let changed = s.doc.assembly.joints.iter().filter(|j| j.name == "Joint").map(|j| j.id).collect();
    let moving = super::carried(&s.doc, &s.model.state(), &BTreeMap::new(), &changed, &[]);
    assert!(moving.contains(&occurrence(&s, "Bar")) && moving.contains(&occurrence(&s, "Tip")) && !moving.contains(&occurrence(&s, "Base")));
    let (_, even, r) = checks_of(&mut s, "Joint", 120.0);
    assert!(200.0 * 120_f64.to_radians() / even as f64 <= 0.15, "{even}");
    assert!(stopped_by(&r["stopped_by_contact"], "Tip", "Post"), "{r}");
}

/// A contact set of two parts that stand still, with the bar that turns in none: there is no travel to go by, and
/// the bar gets where it is driven and dragged, however far away the two are.
#[test]
fn a_contact_set_that_stands_still_does_not_stop_a_drag_of_another_part() {
    for far in [200.0, 50_000.0] {
        let mut s = bar_on_a_base(300.0, |s| {
            box_part(s, "One", [far, 200.0, 0.0], [10.0; 3]);
            box_part(s, "Two", [far + 20.0, 200.0, 0.0], [10.0; 3]);
        });
        run(&mut s, "contact.disable_all", json!({}));
        run(&mut s, "contact.create", json!({"occurrences": ["One:1", "Two:1"]}));
        run(&mut s, "contact.enable_sets", json!({"enabled": true}));
        let r = run(&mut s.scratch(), "joint.drive", json!({"joint": "Joint", "value": 90}));
        assert!(r["moved"].as_bool().unwrap() && r["stopped_by_contact"].is_null(), "{r}");
        let r = dragged(&mut s);
        assert!(r["reached"].as_bool().unwrap(), "{r}");
    }
}

/// An arm 200 long that slides on the floor under it turns fast onto a wall 2 thick: between two positions its
/// end goes no more than a quarter of that, and it stops on the wall, on a small floor as on one 10 m across and
/// with a second mechanism 5 m away.
#[test]
fn a_fast_arm_stops_on_a_thin_wall_on_a_large_floor_and_beside_a_second_mechanism() {
    for (floor, second) in [(40.0, false), (10_000.0, false), (40.0, true)] {
        let mut s = Session::default();
        box_part(&mut s, "Wall", [-1.0, 150.0, -2.0], [2.0, 40.0, 7.0]);
        box_part(&mut s, "Arm", [10.0, -2.0, -2.0], [190.0, 4.0, 4.0]);
        // The arm slides on it all the way, so that the drive goes by the even spacing.
        box_part(&mut s, "Floor", [-floor / 2.0, -floor / 2.0, -6.0], [floor, floor, 4.0]);
        for (name, grounded) in [("Wall", true), ("Floor", true), ("Arm", false)] {
            let id = occurrence(&s, name);
            run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
        }
        if second {
            second_mechanism(&mut s);
        }
        jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Wall", "Arm");
        run(&mut s, "contact.enable_all", json!({}));
        let (_, even, r) = checks_of(&mut s, "Joint", 115.0);
        let end = 200_f64.det_hypot(2.0) * 115_f64.to_radians();
        assert!(end / even as f64 <= 0.5 && even < super::MAX_SAMPLES, "{even} positions for {end} mm");
        assert!(r["stopped_by_contact"].is_object(), "{r}");
        // The arm's leading face (y = 2 on it) meets the wall's near edge (1, 150): 150 cos - sin = 2.
        let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
        let hand = (2.0 / 150_f64.det_hypot(1.0)).det_acos() - 1_f64.det_atan2(150.0);
        assert!((value - hand).abs() < 1e-3, "{} by hand {}", value.to_degrees(), hand.to_degrees());
        assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    }
}

/// A linkage whose crank turns past the line from its pivot to the rocker's end, as far beyond it as it started
/// before it: the rocker swings out and comes back to the value it started from, and stands at both ends
/// where it stood. It counts as moving, as the crank and the coupler do; the base and another linkage do not.
#[test]
fn a_rocker_that_comes_back_to_its_start_counts_as_moving() {
    let mut s = Session::default();
    box_part(&mut s, "Base", [-20.0, -60.0, -10.0], [160.0, 160.0, 5.0]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    for (name, z) in [("Crank", 0.0), ("Coupler", 10.0), ("Rocker", 0.0)] {
        box_part(&mut s, name, [if name == "Rocker" { 95.0 } else { 0.0 }, 0.0, z], [10.0, 40.0, 5.0]);
    }
    let (pin, end, pivot) = ([30.0, 40.0, 0.0], [100.0, 0.0, 0.0], [100.0, 80.0, 0.0]);
    for (a, b, at, name) in [
        ("Base", "Crank", [0.0; 3], "Joint"),
        ("Crank", "Coupler", pin, "Pin"),
        ("Coupler", "Rocker", end, "End"),
        ("Base", "Rocker", pivot, "Swing"),
    ] {
        joined(&mut s, "revolute", a, b, at, name);
    }
    second_mechanism(&mut s);
    let mut end = s.scratch();
    let turn = -2.0 * 40_f64.det_atan2(30.0).to_degrees();
    let swing = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Swing").unwrap().values[0];
    run(&mut end, "joint.drive", json!({"joint": "Joint", "value": turn / 2.0}));
    assert!(swing(&end).abs() > 0.1, "{}", swing(&end));
    run(&mut end, "joint.drive", json!({"joint": "Joint", "value": turn}));
    assert!(swing(&end).abs() < 1e-6, "{}", swing(&end));
    let changed = s.doc.assembly.joints.iter().filter(|j| j.name == "Joint").map(|j| j.id).collect();
    let moving = super::carried(&s.doc, &s.model.state(), &BTreeMap::new(), &changed, &[]);
    for (name, moves) in [("Crank", true), ("Coupler", true), ("Rocker", true), ("Base", false), ("Second base", false), ("Second bar", false)] {
        assert_eq!(moving.contains(&occurrence(&s, name)), moves, "{name}");
    }
}

/// Chains of three joints, the second turning, sliding or both, folded and unfolded by small moves and by whole
/// turns: at no position between the two ends is the end of the chain further from one of its joints, less what
/// slides, than the radius the drive's even spacing goes by, however far off a part stands still. Where the
/// chain unfolds on the way it does get further than at either end.
#[test]
fn no_point_gets_further_from_a_joint_on_the_way_than_the_radius() {
    let far = Aabb3 { min: Vec3::new(5000.0, 5000.0, 5000.0), max: Vec3::new(5010.0, 5010.0, 5010.0) };
    let mut unfolded = 0;
    for from in [[0.0, 0.0, 0.0], [0.3, -1.2, 0.8], [0.0, -2.9, -2.9], [1.0, 2.5, -2.5]] {
        for turns in [[0.05, 0.1, -0.07], [0.4, 1.2, 0.9], [0.0, 2.5, 0.0], [0.2, 5.8, 5.8], [6.0, -9.0, 14.0]] {
            for slide in [0.0, 30.0] {
                // Where the joints and the end are at `t`: links of 60, 45 (and what slides) and 70.
                let at = |t: f64| {
                    let mut points = vec![Vec3::ZERO];
                    let mut angle = 0.0;
                    for (i, link) in [60.0, 45.0 + slide * t, 70.0].into_iter().enumerate() {
                        angle += from[i] + turns[i] * t;
                        let last = points[i];
                        points.push(Vec3::new(last.x + link * f64::det_cos(angle), last.y + link * f64::det_sin(angle), 0.0));
                    }
                    points
                };
                // The furthest a joint after one, or the end, is from it.
                let furthest = |points: &[Vec3]| {
                    let from = (0..3).filter(|&i| turns[i] != 0.0);
                    from.flat_map(|i| points[i + 1..].iter().map(move |&p| Aabb3 { min: p, max: p }.distance_to(points[i]))).fold(0.0, f64::max)
                };
                let (start, end) = (at(0.0), at(1.0));
                let turning = || (0..3).filter(|&i| turns[i] != 0.0);
                let pivots: Vec<Vec3> = turning().flat_map(|i| [start[i], end[i]]).collect();
                let turned = || turning().map(|i| f64::abs(turns[i]));
                let others = turned().sum::<f64>() - turned().fold(f64::INFINITY, f64::min);
                let moving: Aabb3 = start.iter().chain(&end).copied().collect();
                let corner = |bounds: &Aabb3, from: Vec3| {
                    let of = |i: u32| bounds.point_at_fractions(Vec3::new(f64::from(i & 1), f64::from(i >> 1 & 1), f64::from(i >> 2)));
                    (0..8).map(|i| Aabb3 { min: of(i), max: of(i) }.distance_to(from)).fold(0.0, f64::max)
                };
                let radius = super::Reach::new(&[moving], &[far]).radius(&pivots, slide, others, corner);
                let way = (0..=1000).map(|k| furthest(&at(f64::from(k) / 1000.0))).fold(0.0, f64::max);
                assert!(way <= radius + slide + 1e-9, "{from:?} {turns:?} {slide}: {way} past {radius}");
                assert!(radius < 1000.0, "{from:?} {turns:?} {slide}: {radius}");
                unfolded += usize::from(way > furthest(&start).max(furthest(&end)) + slide + 1.0);
            }
        }
    }
    assert!(unfolded > 5, "{unfolded}");
}

/// A slider carrying a block 100 mm, with a contact set of two grounded parts it does not touch: the pair
/// does not move, so the drive checks one position, where the even count is 40 (a quarter of the 10 mm
/// blocks per position); with the block in the set too, it checks more, but far fewer than that: the
/// block passes 50 mm from the part it is paired with.
#[test]
fn a_pair_that_does_not_move_costs_nothing() {
    let mut s = Session::default();
    for (name, corner) in [("Left", [0, 0, 0]), ("Right", [0, 30, 0]), ("Block", [0, 60, 0])] {
        part(&mut s, name, &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}))]);
    }
    for name in ["Left", "Right"] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
    }
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Block", "at": at, "name": "Rail"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Left", "Right"]}));
    let (checked, even, r) = checks_of(&mut s, "Rail", 100.0);
    assert!(r["stopped_by_contact"].is_null() && (rail_value(&s) - 100.0).abs() < 1e-9, "{r}");
    assert_eq!((checked, even), (1, 40));
    run(&mut s, "contact.create", json!({"occurrences": ["Left", "Block"]}));
    let (checked, even, r) = checks_of(&mut s, "Rail", 0.0);
    assert!(r["stopped_by_contact"].is_null() && rail_value(&s).abs() < 1e-9, "{r}");
    assert!(checked > 1 && checked * 4 < even, "{checked} of {even}");
}

/// Two pegs fixed on a grounded base, standing on it, and a carriage on a slider with a rider fixed on
/// top of it, all in one contact set: each peg and the base, and the rider and the carriage, touch, so
/// their exact boxes meet and their solids are intersected at the start (their faces touch). Over the drive, the carriage
/// runs 100 clear of the base and the pegs, and none of the touching pairs moves against the other
/// (fixed and still, or carried together): the drive checks several positions and decides no pair
/// again past the start.
#[test]
fn pegs_on_a_base_and_parts_carried_together_are_decided_once_a_drive() {
    let mut s = Session::default();
    part(&mut s, "Base", &[("solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [0, 0, -4]}))]);
    let peg = |s: &mut Session, name: &str, base: [f64; 3]| {
        let rim = [base[0] + 2.0, base[1], base[2] + 10.0];
        let cylinder = json!({"radius": 2, "height": 10, "base": base, "axis": [0, 0, 1], "body_name": name});
        part(s, name, &[("solid.cylinder", cylinder), ("solid.chamfer", json!({"edges": [rim], "distance": 0.5}))]);
    };
    peg(&mut s, "Peg 1", [10.0, 10.0, 0.0]);
    peg(&mut s, "Peg 2", [30.0, 10.0, 0.0]);
    part(&mut s, "Carriage", &[("solid.box", json!({"length": 20, "width": 10, "height": 4, "corner": [0, 40, 0]}))]);
    peg(&mut s, "Rider", [10.0, 45.0, 4.0]);
    let base = occurrence(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for (a, b) in [("Base", "Peg 1"), ("Base", "Peg 2"), ("Carriage", "Rider")] {
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": a, "b": b, "name": format!("{b} fixed")}));
    }
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": "Base", "b": "Carriage", "at": at, "name": "Rail"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Peg 1", "Peg 2", "Carriage", "Rider"]}));
    DECIDED.with(|c| c.set(0));
    let (checked, _, r) = checks_of(&mut s, "Rail", 100.0);
    assert!(r["stopped_by_contact"].is_null() && (rail_value(&s) - 100.0).abs() < 1e-9, "{r}");
    assert!(checked > 1, "{checked} positions checked");
    assert_eq!(DECIDED.with(Cell::get), 3, "{checked} positions checked");
}

/// A bar on a hinge `Hinge` 1 above a grounded floor, and still posts standing on the floor where the bar
/// does not reach: `rounded` posts with their top edge rounded, whose curved faces leave them to the solids
/// where they touch the floor, and a square one, decided on its outlines. Contact is on for all.
fn posts_on_a_floor_beside_a_bar(rounded: usize) -> Session {
    let mut s = Session::default();
    part(&mut s, "Floor", &[block([-100.0, -100.0, -5.0], [300.0, 100.0, 0.0], "new")]);
    part(&mut s, "Bar", &[block([-5.0, -5.0, 1.0], [65.0, 5.0, 9.0], "new")]);
    for i in 0..rounded {
        rounded_post(&mut s, &format!("Post {i}"), [100.0 + 20.0 * i as f64, 0.0]);
    }
    part(&mut s, "Square", &[block([95.0, 40.0, 0.0], [105.0, 50.0, 10.0], "new")]);
    run(&mut s, "component.activate", json!({"component": 0}));
    let floor = occurrence(&s, "Floor");
    run(&mut s, "occurrence.ground", json!({"occurrence": floor, "grounded": true}));
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Bar", "at": at, "name": "Hinge"}));
    run(&mut s, "contact.enable_all", json!({}));
    s
}

/// A post of radius 5 and height 10 standing on z = 0 about `at`, its top edge rounded.
fn rounded_post(s: &mut Session, name: &str, at: [f64; 2]) {
    let cylinder = json!({"radius": 5, "height": 10, "base": [at[0], at[1], 0], "body_name": name});
    part(s, name, &[("solid.cylinder", cylinder), ("solid.fillet", json!({"edges": [[at[0] + 5.0, at[1], 10]], "radius": 1}))]);
}

/// The bar of [`posts_on_a_floor_beside_a_bar`] turned in several drives, as a drag does: each post and the
/// floor touch, so the pair is decided on its shape where the first drive starts, and found clear. Neither
/// moves, so no later drive decides it again.
#[test]
fn still_posts_on_a_floor_are_decided_once_over_the_drives_of_a_drag() {
    let mut s = posts_on_a_floor_beside_a_bar(4);
    let decided: Vec<usize> = (1..=6)
        .map(|value| {
            DECIDED.with(|c| c.set(0));
            let r = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": value}));
            assert!(r["stopped_by_contact"].is_null(), "{r}");
            DECIDED.with(Cell::get)
        })
        .collect();
    assert_eq!(decided, [5, 0, 0, 0, 0, 0]);
}

/// Pairs left out as found clear before, since the last call.
fn take_left_out() -> usize {
    super::LEFT_OUT.with(|c| c.replace(0))
}

fn forget_clear_pairs(s: &Session) {
    *s.contact_clear.lock().unwrap() = Default::default();
}

/// `command` in `s` and in `fresh`, the same design whose drives start with no pairs known to be clear: the
/// same reply (the time it took aside) or error, and the same joint values and placements to the bit. The
/// reply, and how many pairs `s` left out.
fn same_without(s: &mut Session, fresh: &mut Session, command: &str, p: Value) -> (Option<Value>, usize) {
    let placed = |s: &Session| -> Vec<u64> {
        let joints = s.doc.assembly.joints.iter().flat_map(|j| j.values.iter());
        let frames = s.doc.occurrences.iter().flat_map(|o| o.transform.iter().flatten());
        joints.chain(frames).map(|v| v.to_bits()).collect()
    };
    let reply = |s: &mut Session| {
        let mut r = s.execute(command, &p).map_err(|e| e.to_string());
        if let Ok(Value::Object(fields)) = &mut r {
            fields.remove("ms");
        }
        r
    };
    take_left_out();
    let kept = reply(s);
    let left_out = take_left_out();
    forget_clear_pairs(fresh);
    let anew = reply(fresh);
    assert_eq!(kept, anew, "{command} {p}");
    assert_eq!(placed(s), placed(fresh), "{command} {p}");
    (kept.ok(), left_out)
}

/// Drives with the pairs of the drive before known to be clear answer as drives that decide every pair, to
/// the bit: free, stopped by a contact and held at it, stopped by a budget and refused for one, after an undo and
/// a redo, after a post is moved into the bar's way and after one changes its shape, with contact switched off
/// and on, with a contact set suppressed, and on a copy of the session that is changed.
#[test]
fn drives_that_know_pairs_are_clear_answer_as_drives_that_decide_them() {
    use crate::cmd::motion::contact_sweep::counts;
    let build = || {
        let mut s = posts_on_a_floor_beside_a_bar(3);
        rounded_post(&mut s, "Stop", [0.0, 50.0]);
        run(&mut s, "component.activate", json!({"component": 0}));
        s
    };
    let (mut s, mut fresh) = (build(), build());
    let hinge = |value: f64| json!({"joint": "Hinge", "value": value});
    let mut drive = |s: &mut Session, value: f64| {
        let (r, left_out) = same_without(s, &mut fresh, "joint.drive", hinge(value));
        (r.is_some_and(|r| r["stopped_by_contact"].is_object()), left_out)
    };
    // Four round posts and a square one on the floor.
    assert_eq!(drive(&mut s, 5.0), (false, 0));
    assert_eq!(drive(&mut s, 10.0), (false, 5));
    assert_eq!(drive(&mut s, 120.0), (true, 5));
    assert!(drive(&mut s, 120.0).0);
    // The bar and the post it stands next to are known to be clear there too.
    assert_eq!(drive(&mut s, 20.0), (false, 6));

    // Out of its budget, stopping there and refused.
    counts::checks(Some(1));
    let mut to_budget = hinge(-60.0);
    to_budget["stop_at_budget"] = json!(true);
    let (r, left_out) = same_without(&mut s, &mut fresh, "joint.drive", to_budget);
    assert!(r.is_some_and(|r| r["stopped_by_budget"].is_object()) && left_out == 5);
    assert!(same_without(&mut s, &mut fresh, "joint.drive", hinge(-300.0)).0.is_none());
    counts::checks(None);
    let mut both = |s: &mut Session, command: &str, p: Value| same_without(s, &mut fresh, command, p);
    both(&mut s, "joint.drive", hinge(0.0));
    assert_eq!(both(&mut s, "joint.drive", hinge(1.0)).1, 5);

    // An undo and a redo each leave behind what was found.
    both(&mut s, "edit.undo", json!({}));
    assert_eq!(both(&mut s, "joint.drive", hinge(2.0)).1, 0);
    both(&mut s, "edit.undo", json!({}));
    both(&mut s, "edit.redo", json!({}));
    assert_eq!(both(&mut s, "joint.drive", hinge(3.0)).1, 0);
    assert_eq!(both(&mut s, "joint.drive", hinge(4.0)).1, 5);

    // A post moved into the bar's way is decided again, alone, and stops the bar.
    let post = occurrence(&s, "Post 0");
    both(&mut s, "occurrence.move", json!({"occurrence": post, "translate": [-60, 30, 0]}));
    assert_eq!(both(&mut s, "joint.drive", hinge(5.0)).1, 4);
    assert!(both(&mut s, "joint.drive", hinge(80.0)).0.unwrap()["stopped_by_contact"].is_object());
    let stopped = s.doc.assembly.joints[0].values[0].to_degrees();
    assert!(stopped > 5.0 && stopped < 37.0, "{stopped}");
    // Sunk into the floor, it is found passing in where the drive starts, which contact then does not stop.
    both(&mut s, "occurrence.move", json!({"occurrence": post, "translate": [0, 0, -1]}));
    assert!(both(&mut s, "joint.drive", hinge(5.0)).0.unwrap()["stopped_by_contact"].is_null());
    both(&mut s, "occurrence.move", json!({"occurrence": post, "translate": [60, -30, 1]}));
    both(&mut s, "joint.drive", hinge(6.0));

    // A post given a foot that reaches under the bar's end: every pair is decided again, and the bar stops.
    assert_eq!(both(&mut s, "joint.drive", hinge(-20.0)).1, 5);
    let component = s.doc.find_component("Post 0").unwrap();
    both(&mut s, "component.activate", json!({"component": component}));
    let (command, foot) = block([50.0, -4.0, 0.0], [100.0, 4.0, 5.0], "join");
    both(&mut s, command, foot);
    both(&mut s, "component.activate", json!({"component": 0}));
    assert_eq!(both(&mut s, "joint.drive", hinge(-19.0)).1, 0);
    assert!(both(&mut s, "joint.drive", hinge(20.0)).0.unwrap()["stopped_by_contact"].is_object());

    // Contact off, a drive through the foot, and on again; then a set of two parts in place of all.
    both(&mut s, "contact.enable_sets", json!({"enabled": false}));
    assert!(both(&mut s, "joint.drive", hinge(40.0)).0.unwrap()["stopped_by_contact"].is_null());
    both(&mut s, "contact.enable_sets", json!({"enabled": true}));
    both(&mut s, "joint.drive", hinge(41.0));
    assert!(both(&mut s, "joint.drive", hinge(0.0)).0.unwrap()["stopped_by_contact"].is_object());
    both(&mut s, "contact.disable_all", json!({}));
    both(&mut s, "contact.create", json!({"occurrences": ["Floor", "Post 1"], "name": "Pair"}));
    both(&mut s, "contact.create", json!({"occurrences": ["Bar", "Stop"]}));
    both(&mut s, "joint.drive", hinge(42.0));
    assert!(both(&mut s, "joint.drive", hinge(43.0)).1 > 0);
    for suppressed in [true, false] {
        both(&mut s, "contact.edit", json!({"set": "Pair", "suppressed": suppressed}));
        both(&mut s, "joint.drive", hinge(44.0));
        assert!(both(&mut s, "joint.drive", hinge(120.0)).0.unwrap()["stopped_by_contact"].is_object());
    }

    // A copy of the session, which shares what was found, with a post moved into the way; then the session.
    let (mut copy, mut fresh_copy) = (s.scratch(), fresh.scratch());
    for (s, fresh) in [(&mut copy, &mut fresh_copy), (&mut s, &mut fresh)] {
        same_without(s, fresh, "contact.enable_all", json!({}));
        let stop = occurrence(s, "Stop");
        same_without(s, fresh, "occurrence.move", json!({"occurrence": stop, "translate": [20, -10, 0]}));
        for value in [30.0, 70.0, 45.0, 170.0] {
            same_without(s, fresh, "joint.drive", hinge(value));
        }
    }
}

/// A ball of radius 4 standing still 1 clear of its seat, a cup of radius 5 in a block held above the floor
/// of [`posts_on_a_floor_beside_a_bar`] where the bar does not reach: decided on their curved faces.
fn ball_in_a_seat(s: &mut Session) {
    let cup = json!({"radius": 5, "center": [120, 60, 11], "operation": "cut"});
    part(s, "Seat", &[block([110.0, 50.0, 1.0], [130.0, 70.0, 11.0], "new"), ("solid.sphere", cup)]);
    part(s, "Ball", &[("solid.sphere", json!({"radius": 4, "center": [120, 60, 11]}))]);
    run(s, "component.activate", json!({"component": 0}));
}

/// As [`drives_that_know_pairs_are_clear_answer_as_drives_that_decide_them`], of a pair decided on its curved
/// faces: a ball still in its seat is left out, and decided again where it is moved in the seat, into the
/// bar's way, which stops the bar, and into the seat's side; also where every search on curved faces runs out
/// of steps.
#[test]
fn drives_that_know_a_curved_pair_is_clear_answer_as_drives_that_decide_it() {
    for cut_short in [false, true] {
        super::CUT_SHORT.with(|c| c.set(cut_short));
        let build = || {
            let mut s = posts_on_a_floor_beside_a_bar(0);
            ball_in_a_seat(&mut s);
            s
        };
        let (mut s, mut fresh) = (build(), build());
        let mut kinds: Vec<_> = decided(&s).into_iter().filter(|kind| *kind != "apart").collect();
        kinds.sort_unstable();
        assert_eq!(kinds, ["curved", "flat"]);
        let ball = occurrence(&s, "Ball");
        let mut both = |s: &mut Session, command: &str, p: Value| same_without(s, &mut fresh, command, p);
        let hinge = |value: f64| json!({"joint": "Hinge", "value": value});
        let by = |x: f64, y: f64, z: f64| json!({"occurrence": ball, "translate": [x, y, z]});
        // The square post on the floor, and the ball in its seat.
        assert_eq!(both(&mut s, "joint.drive", hinge(5.0)).1, 0);
        assert_eq!(both(&mut s, "joint.drive", hinge(10.0)).1, 2);
        both(&mut s, "occurrence.move", by(0.0, 0.0, 0.5));
        assert_eq!(both(&mut s, "joint.drive", hinge(11.0)).1, 1);
        assert_eq!(both(&mut s, "joint.drive", hinge(12.0)).1, 2);

        both(&mut s, "occurrence.move", by(-80.0, -30.0, 0.0));
        assert_eq!(both(&mut s, "joint.drive", hinge(13.0)).1, 1);
        for _ in 0..2 {
            assert!(both(&mut s, "joint.drive", hinge(80.0)).0.unwrap()["stopped_by_contact"].is_object());
        }
        assert!(both(&mut s, "joint.drive", hinge(14.0)).0.unwrap()["stopped_by_contact"].is_null());

        // Passing into the seat where the drive starts, which contact then does not stop.
        both(&mut s, "occurrence.move", by(82.0, 30.0, -0.5));
        assert!(both(&mut s, "joint.drive", hinge(15.0)).0.unwrap()["stopped_by_contact"].is_null());
        both(&mut s, "occurrence.move", by(-2.0, 0.0, 0.0));
        both(&mut s, "joint.drive", hinge(16.0));
        assert_eq!(both(&mut s, "joint.drive", hinge(17.0)).1, 2);
    }
    super::CUT_SHORT.with(|c| c.set(false));
}

/// A pair left out counts against the drive's budgets what deciding it takes: with any part of them spent,
/// a check that knows the pairs of [`posts_on_a_floor_beside_a_bar`] and [`ball_in_a_seat`] to be clear finds
/// the same, runs out where one that decides them does, and leaves the same spent; also where searches on
/// curved faces run out of steps, or that of a pair did before.
#[test]
fn a_pair_left_out_as_clear_counts_against_the_budgets() {
    let mut s = posts_on_a_floor_beside_a_bar(3);
    ball_in_a_seat(&mut s);
    for cut_short in [false, true] {
        super::CUT_SHORT.with(|c| c.set(cut_short));
        let known = super::ContactGeometry::new(&s).unwrap();
        let mut all = super::Spent::default();
        assert!(known.overlaps(&s, &mut all, true).unwrap().is_empty());
        assert!(all.intersections == 3 && all.compared > 0 && all.curved == 4, "{all:?}");
        assert_eq!(all.cut_short.len(), if cut_short { 4 } else { 0 });
        let mut spents = Vec::new();
        for intersections in (0..=4).map(|left| super::MAX_INTERSECTIONS - left) {
            for compared in [0, super::MAX_COMPARED - all.compared, super::MAX_COMPARED - all.compared + 1, super::MAX_COMPARED + 1] {
                spents.push(super::Spent { intersections, compared, ..Default::default() });
            }
        }
        spents.extend((0..=5).map(|left| super::Spent { curved: super::MAX_CURVED - left, ..Default::default() }));
        spents.extend(known.pairs.iter().map(|(a, b, ..)| super::Spent { cut_short: vec![(*a, *b)], ..Default::default() }));
        let mut left_out = Vec::new();
        for spent in spents {
            let check = |g: &ContactGeometry| {
                let mut spent = spent.clone();
                let found = g.overlaps(&s, &mut spent, true).map(|o| o.len()).map_err(|e| e.to_string());
                (found, spent)
            };
            take_left_out();
            let answer = check(&known);
            left_out.push(take_left_out());
            assert_eq!(answer, check(&super::ContactGeometry::new(&s).unwrap()), "{spent:?}");
        }
        assert!((0..=5).all(|n| left_out.contains(&n)), "{left_out:?}");
    }
    super::CUT_SHORT.with(|c| c.set(false));
}

/// A carriage 1 thick runs 20 flush along a grounded plate, so the drive checks a position at least every
/// quarter of its thickness. A peg standing on the carriage is on a slider of its own, linked to the
/// carriage's by a ratio of one and a billionth: between two positions the peg creeps along the carriage
/// by far less than the tolerance a pair is taken as standing still within, over the drive by 20 times
/// it. The peg and the carriage are decided at every position once the peg has crept past that tolerance
/// from the start: a pair is left out only where it stands as it stood at the start, where every pair was
/// decided, not where it stood at the last position, where it may itself have been left out.
#[test]
fn a_pair_creeping_less_than_the_tolerance_between_positions_is_decided_once_it_has_left_its_start() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 200, "width": 40, "height": 10, "corner": [-100, -20, -10]}))]);
    part(&mut s, "Carriage", &[("solid.box", json!({"length": 10, "width": 10, "height": 1, "corner": [0, -5, 0]}))]);
    let cylinder = json!({"radius": 2, "height": 10, "base": [5, 0, 1], "axis": [0, 0, 1], "body_name": "Peg"});
    part(&mut s, "Peg", &[("solid.cylinder", cylinder), ("solid.chamfer", json!({"edges": [[7, 0, 11]], "distance": 0.5}))]);
    let plate = occurrence(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Carriage", "at": at, "name": "Rail"}));
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Peg", "at": at, "name": "Creep"}));
    run(&mut s, "joint.motion_link", json!({"a": "Rail", "b": "Creep", "ratio": 1.000000001}));
    run(&mut s, "contact.create", json!({"occurrences": ["Plate", "Carriage"]}));
    run(&mut s, "contact.create", json!({"occurrences": ["Carriage", "Peg"]}));
    DECIDED.with(|c| c.set(0));
    let (checked, _, r) = checks_of(&mut s, "Rail", 20.0);
    assert!(r["stopped_by_contact"].is_null() && (rail_value(&s) - 20.0).abs() < 1e-9, "{r}");
    let x = |s: &Session, name: &str| apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, occurrence(s, name)), Vec3::ZERO).x;
    let creep = x(&s, "Peg") - x(&s, "Carriage");
    assert!((creep - 2e-8).abs() < 1e-10 && checked > 40, "crept {creep} over {checked} positions");
    // The carriage and the plate at the start and at every position; the peg and the carriage at the start and
    // at every position past the first of the 20 mm (a twentieth of them, and one more for rounding).
    let decided = DECIDED.with(Cell::get);
    assert!(decided >= 2 * (checked + 1) - checked / 20 - 1, "{decided} pairs decided over {checked} positions");
}

/// A scissor lift of two stages (four bars 80 between end pins, about y; a slider at its foot and at its
/// platform): seven revolutes and two sliders turn and slide a little each in closed loops as its lift
/// pin turns. Raised toward a grounded ceiling, it stops where the platform's top meets it, as worked by
/// hand, checking under half of the even count: bars beside each other move against each other within a
/// step of their boxes, so most of its stretches are an even spacing.
#[test]
fn a_closed_loop_where_many_joints_turn_a_little_stops_where_it_meets() {
    let (a, z0, zc) = (40.0_f64, 10.0_f64, 120.0_f64);
    let (span, rise) = (2.0 * a * 30_f64.to_radians().det_cos(), 2.0 * a * 30_f64.to_radians().det_sin());
    let mut s = Session::default();
    let slab = |w: f64, d: f64, h: f64, c: [f64; 3]| json!({"length": w, "width": d, "height": h, "corner": c});
    part(&mut s, "Base", &[("solid.box", slab(span + 60.0, 21.0, 4.0, [-30.0, -5.0, 0.0]))]);
    part(&mut s, "Ceiling", &[("solid.box", slab(span + 60.0, 21.0, 6.0, [-30.0, -5.0, zc]))]);
    for name in ["Base", "Ceiling"] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
    }
    let bar = |s: &mut Session, name: &str, p0: [f64; 2], p1: [f64; 2], y0: f64| {
        let sketch = json!({"plane": "XZ", "offset": y0, "name": format!("{name} sketch")});
        let slot = json!({"p0": [p0[0], -p0[1]], "p1": [p1[0], -p1[1]], "width": 10});
        let body = json!({"distance": 5, "operation": "new", "body_name": name});
        part(s, name, &[("sketch.create", sketch), ("sketch.slot.center_to_center", slot), ("sketch.finish", json!({})), ("solid.extrude", body)]);
    };
    for k in 0..2 {
        let (zk, zk1) = (z0 + k as f64 * rise, z0 + (k + 1) as f64 * rise);
        bar(&mut s, &format!("L{k}"), [0.0, zk], [span, zk1], 0.0);
        bar(&mut s, &format!("R{k}"), [span, zk], [0.0, zk1], 6.0);
    }
    let top = z0 + 2.0 * rise;
    part(&mut s, "Platform", &[("solid.box", slab(span + 20.0, 15.0, 4.0, [-10.0, -2.0, top + 6.0]))]);
    part(&mut s, "Foot", &[("solid.box", slab(8.0, 4.0, 4.0, [span - 4.0, -10.0, z0 - 2.0]))]);
    part(&mut s, "Shoe", &[("solid.box", slab(8.0, 4.0, 4.0, [span - 4.0, -10.0, top - 2.0]))]);
    let pin = |s: &mut Session, a: &str, b: &str, p: [f64; 3], name: &str, kind: &str, z: [f64; 3]| {
        run(s, "joint.as_built", json!({"type": kind, "a": a, "b": b, "at": {"occurrence": a, "point": p, "z": z}, "name": name}));
    };
    let (y, x) = ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    pin(&mut s, "Base", "L0", [0.0, 0.0, z0], "Lift", "revolute", y);
    pin(&mut s, "Base", "Foot", [span, 0.0, z0], "Foot slide", "slider", x);
    pin(&mut s, "Foot", "R0", [span, 0.0, z0], "Foot pin", "revolute", y);
    for k in 0..2 {
        let zk = z0 + k as f64 * rise;
        pin(&mut s, &format!("L{k}"), &format!("R{k}"), [span / 2.0, 0.0, zk + rise / 2.0], &format!("X{k}"), "revolute", y);
    }
    pin(&mut s, "R0", "L1", [0.0, 0.0, z0 + rise], "Lc", "revolute", y);
    pin(&mut s, "L0", "R1", [span, 0.0, z0 + rise], "Rc", "revolute", y);
    pin(&mut s, "R1", "Platform", [0.0, 0.0, top], "Top pin", "revolute", y);
    pin(&mut s, "Platform", "Shoe", [span, 0.0, top], "Shoe slide", "slider", x);
    pin(&mut s, "Shoe", "L1", [span, 0.0, top], "Shoe pin", "revolute", y);
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Ceiling", "Platform", "L0", "R0", "L1", "R1"]}));
    let (checked, even, r) = checks_of(&mut s, "Lift", -20.0);
    assert!(r["stopped_by_contact"].is_object() && r["stopped_by_loop"].is_null(), "{r}");
    // The platform's top (pin line + 10) at the ceiling: 2 stages of 2a sin(phi) from z0.
    let phi = ((zc - 10.0 - z0) / (4.0 * a)).det_asin();
    let lift = s.doc.assembly.joints.iter().find(|j| j.name == "Lift").unwrap().values[0];
    assert!((lift + (phi - 30_f64.to_radians())).abs() < 1e-5, "{} by hand {}", lift.to_degrees(), 30.0 - phi.to_degrees());
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    assert!(checked * 2 < even, "{checked} of {even}");
}

/// A crank-rocker four-bar about z (ground pivots 450 apart, crank 200, coupler 500, rocker 400) driven 3°
/// through the rocker's dead point, where crank and coupler line up and the rocker turns back while the
/// crank turns on: the rocker's angle is nearly the same at both ends of the drive. A grounded foil 0.2
/// thick stands 0.05 inside the farthest the rocker's box reaches there, and at both ends the box is some
/// 0.15 clear of it. The drive stops where the box first meets the foil, as worked by hand.
#[test]
fn a_rocker_turning_back_at_its_dead_point_stops_on_a_foil_it_reaches_only_there() {
    let (crank, coupler, rocker, o4, pen) = (200.0_f64, 500.0_f64, 400.0_f64, [450.0_f64, 0.0_f64], 0.05_f64);
    // Where circles about `p` (radius `r`) and `q` (radius `s`) meet, the crossing nearer `near`.
    let circles = |p: [f64; 2], r: f64, q: [f64; 2], s: f64, near: [f64; 2]| {
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let l = dx.det_hypot(dy);
        let a = (r * r - s * s + l * l) / (2.0 * l);
        let (h, mx, my) = ((r * r - a * a).max(0.0).sqrt() / l, p[0] + dx * a / l, p[1] + dy * a / l);
        let [m, n] = [[mx - dy * h, my + dx * h], [mx + dy * h, my - dx * h]];
        if (m[0] - near[0]).det_hypot(m[1] - near[1]) <= (n[0] - near[0]).det_hypot(n[1] - near[1]) { m } else { n }
    };
    let dead = circles([0.0, 0.0], crank + coupler, o4, rocker, [600.0, 400.0]);
    let at_dead = dead[1].det_atan2(dead[0]);
    let start = at_dead + 1.5_f64.to_radians();
    let pin = |t: f64| [crank * t.det_cos(), crank * t.det_sin()];
    let rocker_pin = |t: f64| circles(pin(t), coupler, o4, rocker, dead);
    let swing = |q: [f64; 2]| q[1].det_atan2(q[0] - o4[0]);
    let (p, q) = (pin(start), rocker_pin(start));
    // The rocker's 20 mm box (corner at its pin as built) with the crank at `t`: its corners in XY.
    let corners = |t: f64| {
        let (sin, cos) = (swing(rocker_pin(t)) - swing(q)).det_sin_cos();
        [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]].map(|[x, y]| {
            let (dx, dy) = (q[0] + x - o4[0], q[1] + y);
            [o4[0] + dx * cos - dy * sin, dx * sin + dy * cos]
        })
    };
    let reach = |t: f64| corners(t).iter().map(|c| c[0]).fold(f64::NEG_INFINITY, f64::max);
    let far = reach(at_dead);
    assert!(far - reach(start) > 2.0 * pen && far - reach(start - 3_f64.to_radians()) > 2.0 * pen, "the ends are clear");
    let (y0, y1) = corners(at_dead).iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), c| (a.min(c[1]), b.max(c[1])));
    let mut s = Session::default();
    let cube = |c: [f64; 2]| ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [c[0], c[1], -50]}));
    part(&mut s, "Ground", &[cube([-10.0, -10.0])]);
    part(&mut s, "Crank", &[cube([p[0] - 10.0, p[1] - 10.0])]);
    part(&mut s, "Coupler", &[cube([(p[0] + q[0]) / 2.0 - 10.0, (p[1] + q[1]) / 2.0 - 10.0])]);
    part(&mut s, "Rocker", &[cube(q)]);
    let foil = json!({"length": 0.2, "width": y1 - y0 + 20.0, "height": 40, "corner": [far - pen, y0 - 10.0, -60]});
    part(&mut s, "Foil", &[("solid.box", foil)]);
    for (name, grounded) in [("Ground", true), ("Crank", false), ("Coupler", false), ("Rocker", false), ("Foil", true)] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    for (a, b, at, name) in [
        ("Ground", "Crank", [0.0, 0.0], "Crank"),
        ("Crank", "Coupler", p, "Crank pin"),
        ("Coupler", "Rocker", q, "Rocker pin"),
        ("Ground", "Rocker", o4, "Rocker"),
    ] {
        let at = json!({"occurrence": a, "point": [at[0], at[1], -40], "z": [0, 0, 1]});
        run(&mut s, "joint.as_built", json!({"type": "revolute", "a": a, "b": b, "at": at, "name": name}));
    }
    run(&mut s, "contact.create", json!({"occurrences": ["Rocker", "Foil"]}));
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    use crate::cmd::motion::contact_sweep::counts;
    counts::take_middles();
    let r = run(&mut s, "joint.drive", json!({"joint": "Crank", "value": -3}));
    assert!(r["stopped_by_contact"].is_object(), "the drive ran past the foil: {r}");
    // Its ends alone show the rocker where it started: the stretches are judged through their middles.
    assert!(counts::take_middles() > 0);
    // By hand: where the box's far corner, coming out to the dead point, first reaches the foil.
    let (mut lo, mut hi) = (at_dead, start);
    while hi - lo > 1e-12 {
        let mid = 0.5 * (lo + hi);
        if reach(mid) >= far - pen { lo = mid } else { hi = mid }
    }
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Crank").unwrap().values[0];
    // Near the dead point the box comes out slowly (some 7 mm a radian there): a stop a ten-thousandth of
    // a millimetre short is some 1.5e-5 rad of the crank.
    let hand = hi - start;
    assert!(value >= hand - 1e-9 && value - hand < 1e-4, "{}° by hand {}°", value.to_degrees(), hand.to_degrees());
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// A block slid along x lies flush on a grounded track from 20 mm on (bottom on top, touching, not passing in)
/// and runs into a step of the track at 50. The drive's first stretch reaches past the step; the positions
/// between are checked on the even spacing until it is one spacing wide, so the drive stops within one
/// spacing short of the step, as checking every even position would, not where the block first touches the
/// track.
#[test]
fn a_block_running_flush_along_a_track_stops_at_its_step_not_where_it_first_touches() {
    use crate::cmd::motion::contact_sweep::counts;
    let mut s = Session::default();
    part(&mut s, "Track", &[slab(30.0, 100.0, [0.0, 10.0], "new"), slab(60.0, 100.0, [10.0, 15.0], "join")]);
    part(&mut s, "Block", &[slab(0.0, 10.0, [10.0, 20.0], "new")]);
    for (name, grounded) in [("Track", true), ("Block", false)] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Track", "Block");
    counts::take_narrowed();
    let (_, even, r) = checks_of(&mut s, "Joint", 70.0);
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    let spacing = 70.0 / even as f64;
    assert!(value <= 50.0 + 1e-9 && value >= 50.0 - spacing - 1e-9, "stopped at {value}, the step is at 50, the spacing {spacing}");
    assert!(counts::take_narrowed() > 0);
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// A block 10 x 10 x 10 on an arm turning about z (x 45 to 55, y -5 to 5) lies flush on a grounded plate
/// 120 square, two of its top edges chamfered so that the pair is not flat, and turns into a
/// wall on the plate whose face is at y = 25. A grounded cube 1000 out in a contact set with it makes the
/// even spacing a seventh of a degree. The block and the plate, at rest on each other as on a contact a drag
/// holds, could pass into each other anywhere along the way, so the drive checks every even position while
/// the block moves along the plate: it runs on to within one spacing (and its mesh's allowance) short of the
/// wall, as checking every even position does, not where it started.
#[test]
fn a_block_resting_flush_on_a_plate_runs_along_it_to_a_wall() {
    let mut s = Session::default();
    let plate = ("solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0]}));
    let wall = ("solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [40, 25, 10], "operation": "join"}));
    part(&mut s, "Plate", &[plate, wall]);
    part(&mut s, "Far", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [1000, -5, 10]}))]);
    let block = ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [45, -5, 10]}));
    let chamfer = ("solid.chamfer", json!({"edges": [[45, 0, 20], [50, -5, 20]], "distance": 2}));
    part(&mut s, "Block", &[block, chamfer]);
    for (name, grounded) in [("Plate", true), ("Far", true), ("Block", false)] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Plate", "Block");
    run(&mut s, "contact.create", json!({"occurrences": ["Far", "Block"]}));
    assert_eq!(flat_pairs(&s), 0);
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    let (_, even, r) = checks_of(&mut s, "Joint", 40.0);
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    // By hand: the block's corner at (55, 5) reaches y = 25 where 55 sin a + 5 cos a = 25.
    let (mut lo, mut hi) = (0.0_f64, 40_f64.to_radians());
    while hi - lo > 1e-12 {
        let mid = 0.5 * (lo + hi);
        if 55.0 * mid.det_sin() + 5.0 * mid.det_cos() < 25.0 { lo = mid } else { hi = mid }
    }
    let spacing = 40_f64.to_radians() / even as f64;
    assert!(value <= lo + 1e-9 && value >= lo - spacing - 1e-4, "stopped at {value} rad, the wall at {lo}, the spacing {spacing}");
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// A block 10 x 10 x 10, two of its top edges chamfered, lies flush on a grounded plate and slides 2.6 mm
/// along x (the even spacing half that) toward a grounded wall 1 mm ahead; 2 mm ahead the plate steps up
/// half a millimetre. A first stretch longer than the even spacing would end past the step, where the block
/// is in the plate it rested on at the start and in the wall; the even spacing's first position finds it in
/// the wall alone, which it was clear of at the start: the drive closes in on the wall, not stopping where
/// it started.
#[test]
fn a_block_resting_on_a_plate_closes_in_on_a_wall_it_meets_within_the_first_even_spacing() {
    let mut s = Session::default();
    let plate = ("solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0]}));
    let step = ("solid.box", json!({"length": 48, "width": 120, "height": 0.5, "corner": [12, -60, 10], "operation": "join"}));
    part(&mut s, "Plate", &[plate, step]);
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [11, -10, 10.5]}))]);
    let block = ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, -5, 10]}));
    let chamfer = ("solid.chamfer", json!({"edges": [[0, 0, 20], [5, -5, 20]], "distance": 2}));
    part(&mut s, "Block", &[block, chamfer]);
    for (name, grounded) in [("Plate", true), ("Wall", true), ("Block", false)] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Plate", "Block");
    run(&mut s, "contact.create", json!({"occurrences": ["Wall", "Block"]}));
    assert_eq!(flat_pairs(&s), 0);
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    let (_, even, r) = checks_of(&mut s, "Joint", 2.6);
    assert_eq!(even, 2);
    assert!(stopped_by(&r["stopped_by_contact"], "Wall", "Block"), "{r}");
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    // Short of it by up to the tolerance of the contact meshes, a thousandth of the block's size (0.017),
    // not by the even spacing (1.3).
    assert!((1.0 - 0.02..=1.0 + 1e-9).contains(&value), "stopped at {value}, the wall is 1 ahead");
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// Two 10 mm cubes, the first grounded at the origin, the second at (10.4, 8.4, 0) on a slider along
/// (-1, 1, 0). The drive moves it 2 mm along -x and 2 mm along y: its corner passes through the grounded
/// cube's edge from a fifth to four fifths of the way, clear at both ends. The even spacing is half the
/// way, so checking every even position finds it wherever they fall.
fn a_corner_clipped_on_a_slider(s: &mut Session) {
    part(s, "Fixed", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}))]);
    part(s, "Moving", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10.4, 8.4, 0]}))]);
    for (name, grounded) in [("Fixed", true), ("Moving", false)] {
        let id = occurrence(s, name);
        run(s, "occurrence.ground", json!({"occurrence": id, "grounded": grounded}));
    }
    jointed(s, "slider", [-1.0, 1.0, 0.0], "Fixed", "Moving");
}

/// The cube of [`a_corner_clipped_on_a_slider`] passes into the other for three fifths of the way, longer
/// than the even spacing: a stretch checked only at its end must not pass over it.
#[test]
fn a_corner_clipped_for_longer_than_the_even_spacing_stops_the_drive() {
    let mut s = Session::default();
    a_corner_clipped_on_a_slider(&mut s);
    let (_, even, r) = checks_of(&mut s, "Joint", 2.0 * 2_f64.sqrt());
    assert_eq!(even, 2);
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    // The corner meets the face at x = 10 a fifth of the way; closing in stops short of it by up to the
    // tolerance of the contact meshes, a thousandth of the cubes' size (0.017 mm, 0.024 along the slider).
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    let touch = 0.4 * 2_f64.sqrt();
    assert!((touch - 0.03..=touch + 1e-6).contains(&value), "stopped at {value}, the cubes touch at {touch}");
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// The slider of [`a_corner_clipped_on_a_slider`] follows an input revolute whose pivot stands 1000 mm off
/// (a motion link; the input's part is in no contact set): 5 degrees of the input slide the cube the same
/// way. The pivot's reach makes the even spacing a thirty-seventh of the way, so the cubes move far less
/// against each other in one spacing than any point could: the pair passes in for many even spacings, and
/// the drive stops where they touch.
#[test]
fn a_corner_clipped_by_a_slow_follower_for_many_even_spacings_stops_the_drive() {
    let mut s = Session::default();
    a_corner_clipped_on_a_slider(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Input"}));
    let pivot = json!({"type": "revolute", "a": {"occurrence": 0, "point": [1000, 0, 0]}, "b": {"occurrence": "Input", "point": [1000, 0, 0]}, "flip": true, "name": "Input Joint"});
    run(&mut s, "joint.create", pivot);
    run(&mut s, "joint.motion_link", json!({"a": "Input Joint", "b": "Joint", "ratio": 0.4 * 2_f64.sqrt()}));
    let (_, even, r) = checks_of(&mut s, "Input Joint", 5.0);
    assert!(even > 30, "{even}");
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    // A fifth of the way, 1 degree, less the tolerance of the contact meshes (0.024 mm along the slider).
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Input Joint").unwrap().values[0].to_degrees();
    assert!((1.0 - 0.05..=1.0 + 1e-6).contains(&value), "stopped at {value} degrees, the cubes touch at 1");
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// An arm on a revolute follows an input revolute 144 times over (a motion link; the input's part is in no
/// contact set): 5 degrees of the input turn it twice round, through a blocker a quarter turn on. At the
/// start, half way and at the end the arm stands alike; the drive stops on the blocker.
#[test]
fn an_arm_linked_to_turn_twice_round_stops_on_a_blocker_in_its_first_quarter_turn() {
    let mut s = Session::default();
    for (name, corner) in [("Arm", [20, -2, -2]), ("Blocker", [-2, 20, -2])] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": corner}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Input", "grounded": false}));
    for (name, occurrence) in [("Pivot", "Arm"), ("Input Joint", "Input")] {
        let pivot = json!({"type": "revolute", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": occurrence, "point": [0,0,0]}, "flip": true, "name": name});
        run(&mut s, "joint.create", pivot);
    }
    run(&mut s, "joint.motion_link", json!({"a": "Input Joint", "b": "Pivot", "ratio": 144}));
    run(&mut s, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Input Joint", "value": "5 deg"}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let input = s.doc.assembly.joints.iter().find(|j| j.name == "Input Joint").unwrap().values[0] * 144.0;
    assert!(input > 60_f64.to_radians() && input < 90_f64.to_radians(), "the arm stopped at {} degrees", input.to_degrees());
    let arm = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, occurrence(&s, "Arm")), Vec3::new(22.0, 0.0, 0.0));
    assert!(arm.y > 20.0 && arm.x > 2.0, "{arm:?}");
}

/// A slider passes a row of grounded posts, each a member of the contact set of its own, without meeting
/// any: of the pairs of the set, only those with the slider move, and a stretch of the drive measures how
/// far those move, not the pairs of two posts, whose number grows with the square of the posts'.
#[test]
fn a_drive_past_a_set_of_many_still_bodies_measures_only_the_pairs_that_move() {
    let posts = 8;
    let mut s = Session::default();
    let mut names = Vec::new();
    for i in 0..posts {
        let name = format!("Post{i}");
        part(&mut s, &name, &[("solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [15 + 12 * i, 12, 0]}))]);
        let id = occurrence(&s, &name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
        names.push(name);
    }
    part(&mut s, "Slider", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}))]);
    names.push("Slider".to_string());
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slider", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": names}));
    assert_eq!(ContactGeometry::new(&s).unwrap().pairs.len(), posts * (posts + 1) / 2);
    super::counts::take_stretches();
    let (value, stopped) = drive(&mut s, json!(100));
    let (stretches, measured) = super::counts::take_stretches();
    assert!(!stopped && (value - 100.0).abs() < 1e-9, "{value}");
    assert!(stretches > 0);
    assert_eq!(measured, stretches * posts, "pairs measured in {stretches} stretches");
}

/// A block pressed into the plate it rests on, a little further each time, stops where it is: the gap
/// that tells the two are at rest is measured once a drive.
#[test]
fn a_part_pressed_into_what_it_rests_on_measures_its_rest_once() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}))]);
    part(&mut s, "Block", &[("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 40, 10]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Block");
    let (rest, stopped) = drive(&mut s, json!(-5));
    assert!(stopped && rest.abs() <= 1e-6, "{rest}");
    for _ in 0..2 {
        super::counts::take_rests();
        let (value, stopped) = drive(&mut s, json!(rest - 0.01));
        assert!(stopped && value == rest, "{value}, at rest at {rest}");
        assert_eq!(super::counts::take_rests(), 1);
    }
}

/// Which check decides each pair of the design's contact sets where they stand, in the order of the
/// pairs: `flat` on outlines, `curved` on faces, `solids` intersected (also where the faces leave it
/// undecided), `apart` where their boxes do not meet.
fn decided(s: &Session) -> Vec<&'static str> {
    let g = super::ContactGeometry::new(s).unwrap();
    let frames = g.frames(s).unwrap();
    let by = |a: usize, b: usize| {
        let mut spent = super::Spent::default();
        g.overlaps_among(&frames, None, &mut spent, true, |pair| pair == (a, b)).unwrap();
        match spent {
            super::Spent { intersections: 1.., .. } => "solids",
            super::Spent { curved: 1.., .. } => "curved",
            super::Spent { compared: 1.., .. } => "flat",
            _ => "apart",
        }
    };
    g.pairs.iter().map(|(a, b, ..)| by(*a, *b)).collect()
}

/// The touch band of the design's contact sets.
fn touch(s: &Session) -> f64 {
    super::ContactGeometry::new(s).unwrap().touch_band()
}

/// A plate with a countersunk hole on a screw's head, on a slider along x, the countersink 0.5 lower than
/// the head and 0.5 wider at every height.
fn countersunk() -> Session {
    let mut s = Session::default();
    part(&mut s, "Screw", &[("solid.cone", json!({"base": [0, 0, 3], "axis": [0, 0, 1], "radius": 3, "top_radius": 6, "height": 3}))]);
    part(
        &mut s,
        "Plate",
        &[
            ("solid.box", json!({"length": 40, "width": 40, "height": 6, "corner": [-20, -20, -0.5]})),
            ("solid.cylinder", json!({"radius": 3, "height": 6, "base": [0, 0, -0.5], "operation": "cut"})),
            ("solid.chamfer", json!({"edges": [[3, 0, 5.5]], "distance": 3})),
        ],
    );
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Screw", "Plate");
    s
}

/// The countersunk plate, 0.5 low on the head, slid along x.
/// Each cone's radius grows by 1 for each 1 up, the countersink's 0.5 wider at every height: the near
/// sides meet after a slide of 0.5, and the gap square to the cones is the rest of the slide over the
/// square root of 2. It stops short of that, out of the touch band, where a second drive stays and
/// nothing overlaps.
#[test]
fn a_countersunk_plate_stops_on_the_head_and_stays() {
    let mut s = countersunk();
    let band = touch(&s);
    let (value, stopped) = drive(&mut s, json!(2));
    let bands = (0.5 - value) / std::f64::consts::SQRT_2 / band;
    assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
    assert_eq!(decided(&s), ["curved"], "clear on the faces where it rests");
    let overlaps = run(&mut s, "inspect.clearance", json!({}));
    assert!(overlaps["overlaps"].as_array().unwrap().is_empty(), "{overlaps}");
    assert_eq!(drive(&mut s, json!(2)), (value, true), "a second drive stays");
}

/// The same plate slid the other way, by 1 in two samples of 0.5: the second lands where the cones
/// touch, which the solids find clear and the faces leave undecided. The drive closes in from there on
/// the faces' distance, not past contact, and a second drive stays.
#[test]
fn a_countersunk_plate_stops_on_the_head_from_a_sample_that_touches() {
    let mut s = countersunk();
    let band = touch(&s);
    let (value, stopped) = drive(&mut s, json!(-1));
    assert!(stopped && value >= -0.5 && value < -0.5 + 2.1 * band * std::f64::consts::SQRT_2, "{value}");
    let overlaps = run(&mut s, "inspect.clearance", json!({}));
    assert!(overlaps["overlaps"].as_array().unwrap().is_empty(), "{overlaps}");
    assert_eq!(drive(&mut s, json!(-1)), (value, true), "a second drive stays");
}

/// A cone lowered into a countersink cut in half through its axis, the cone's seam in the plane of the
/// cut: 1.992 deep and as wide, over a hole of radius 2.931, its lower edge at 8 - 1.992 = 6.008. The
/// cone's radius grows by (4.669 - 2.014) / 4.091 for each 1 up, less than the countersink's 1, so it
/// meets that edge, where it is 2.931 wide, after 25.979 - 6.008 + (2.931 - 2.014) / 0.649 = 21.384.
/// The gap square to its side is the rest of the way times the sine of its half-angle.
#[test]
fn a_cone_stops_in_a_countersink_cut_in_half_and_stays() {
    let mut s = Session::default();
    part(
        &mut s,
        "Block",
        &[
            ("solid.box", json!({"length": 30, "width": 30, "height": 8, "corner": [-15, -15, 0]})),
            ("solid.cylinder", json!({"radius": 2.931, "height": 8, "base": [0, 0, 0], "operation": "cut"})),
            ("solid.chamfer", json!({"edges": [[2.931, 0, 8]], "distance": 1.992})),
            ("solid.box", json!({"length": 30, "width": 15, "height": 8, "corner": [-15, -15, 0], "operation": "cut"})),
        ],
    );
    let cone = json!({"base": [0, 0, 25.979], "axis": [0, 0, 1], "radius": 2.014, "top_radius": 4.669, "height": 4.091});
    part(&mut s, "Cone", &[("solid.cone", cone)]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Cone");
    let band = touch(&s);
    let slope = (4.669 - 2.014) / 4.091;
    let travel = 25.979 - 6.008 + (2.931 - 2.014) / slope;
    assert!((travel - 21.384_f64).abs() < 5e-4, "{travel}");
    let (value, stopped) = drive(&mut s, json!(-21.5));
    let bands = (value + travel) * slope / 1_f64.det_hypot(slope) / band;
    assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
    assert_eq!(decided(&s), ["curved"], "clear on the faces where it rests");
    let overlaps = run(&mut s, "inspect.clearance", json!({}));
    assert!(overlaps["overlaps"].as_array().unwrap().is_empty(), "{overlaps}");
    assert_eq!(drive(&mut s, json!(-21.5)), (value, true), "a second drive stays");
}

/// A ball of radius 4 lowered into a cup of radius 5 whose centre is 10 below the ball's: it seats when
/// the centres are 5 - 4 = 1 apart, after 11.
#[test]
fn a_ball_stops_in_its_socket() {
    let mut s = Session::default();
    let cup = json!({"radius": 5, "center": [0, 0, 10], "operation": "cut"});
    part(&mut s, "Socket", &[("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 0]})), ("solid.sphere", cup)]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 4, "center": [0, 0, 20]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Socket", "Ball");
    let band = touch(&s);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-20));
        let bands = (value + 11.0) / band;
        assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
        assert_eq!(decided(&s), ["curved"]);
    }
}

/// A pin of radius 2.5 with a cone at its tip, its end at 10, and a shoulder of radius 6 from 30, slides
/// down a bore of radius 3 in a block from 0 to 20. With a floor at 4 its end meets the floor after 6;
/// with the bore through, the shoulder meets the block's top after 10.
#[test]
fn a_pin_slides_in_a_bore_until_its_end_or_shoulder_meets_a_wall() {
    for (floor, want) in [(4.0, -6.0), (0.0, -10.0)] {
        let mut s = Session::default();
        let bore = json!({"radius": 3, "height": 20.0 - floor, "base": [0, 0, floor], "operation": "cut"});
        part(&mut s, "Block", &[("solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [-15, -15, 0]})), ("solid.cylinder", bore)]);
        let tip = json!({"base": [0, 0, 10], "axis": [0, 0, 1], "radius": 0.5, "top_radius": 2.5, "height": 2, "operation": "join"});
        let shoulder = json!({"radius": 6, "height": 3, "base": [0, 0, 30], "operation": "join"});
        part(
            &mut s,
            "Pin",
            &[("solid.cylinder", json!({"radius": 2.5, "height": 38, "base": [0, 0, 12]})), ("solid.cone", tip), ("solid.cylinder", shoulder)],
        );
        jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Pin");
        assert_eq!(flat_pairs(&s), 0, "the cone leaves the pin to its faces");
        let band = touch(&s);
        let (value, stopped) = drive(&mut s, json!(-30));
        let bands = (value - want) / band;
        assert!(stopped && bands > 1.4 && bands < 2.1, "floor {floor}: {value}, {bands} bands short");
        assert_eq!(decided(&s), ["curved"], "floor {floor}");
    }
}

/// A pin of radius 2 and length 10, its axis tilted 30 degrees up from x and its base at (20, 0, 0),
/// turns about z toward a wall whose face is at y = 15. The highest y of a circle is its centre's plus
/// the radius times the part of y square to its axis, so the far rim reaches
/// (20 + 10 cos 30) sin t + 2 sqrt(1 - cos^2 30 sin^2 t): it meets the wall where that is 15.
#[test]
fn a_tilted_pin_on_a_revolute_stops_with_its_rim_on_a_wall() {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 80, "width": 10, "height": 40, "corner": [-40, 15, -20]}))]);
    let tilt = 30_f64.to_radians();
    let pin = json!({"radius": 2, "height": 10, "base": [20, 0, 0], "axis": [tilt.det_cos(), 0, tilt.det_sin()]});
    part(&mut s, "Pin", &[("solid.cylinder", pin)]);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Wall", "Pin");
    let reach = |t: f64| (20.0 + 10.0 * tilt.det_cos()) * t.det_sin() + 2.0 * (1.0 - (tilt.det_cos() * t.det_sin()).det_powi(2)).sqrt();
    let (mut lo, mut hi) = (0.0, std::f64::consts::FRAC_PI_2);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if reach(mid) < 15.0 { lo = mid } else { hi = mid }
    }
    assert!((lo.to_degrees() - 26.9).abs() < 0.5, "{}", lo.to_degrees());
    let band = touch(&s);
    for _ in 0..2 {
        let (angle, stopped) = drive(&mut s, json!("60 deg"));
        let bands = (15.0 - reach(angle)) / band;
        assert!(stopped && angle < lo && bands > 1.4 && bands < 2.1, "{} deg, {bands} bands short", angle.to_degrees());
    }
}

/// A cube from z = 10 lowered onto a plate whose top, through the origin, is tilted 20 degrees about
/// (1, 1, 0): its normal is (s, -s, c sqrt 2) / sqrt 2 (either way about), so the corner at
/// (-5, 5, 10) or (5, -5, 10) is lowest along it, at 10 c - 10 s / sqrt 2, and meets the top after
/// 10 - 10 tan 20 / sqrt 2. The gap along the normal is cos 20 times the rest of the way.
#[test]
fn a_cube_corner_stops_on_a_tilted_plate() {
    let mut s = Session::default();
    part(
        &mut s,
        "Plate",
        &[
            ("solid.box", json!({"length": 40, "width": 40, "height": 4, "corner": [-20, -20, -4], "body_name": "Tilted"})),
            ("solid.move", json!({"bodies": ["Tilted"], "axis": [1, 1, 0], "origin": [0, 0, 0], "angle": "20 deg"})),
        ],
    );
    part(&mut s, "Cube", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 10]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Cube");
    assert_eq!(flat_pairs(&s), 0);
    let tilt = 20_f64.to_radians();
    let want = -10.0 + 10.0 * tilt.det_tan() / std::f64::consts::SQRT_2;
    let band = touch(&s);
    let (value, stopped) = drive(&mut s, json!(-20));
    let bands = (value - want) * tilt.det_cos() / band;
    assert!(stopped && bands > 1.4 && bands < 2.1, "{value} for {want}, {bands} bands short");
    assert_eq!(decided(&s), ["curved"]);
}

/// A bar of radius 5 along x, its near end at `front`, its far end cut slanted (an ellipse, which the
/// faces are not read with), in a component of its own.
fn slanted_bar(name: &str, front: f64, y: f64) -> Vec<(&'static str, Value)> {
    let (body, tool) = (format!("{name} bar"), format!("{name} tool"));
    vec![
        ("solid.cylinder", json!({"radius": 5, "height": 10, "base": [front, y, 0], "axis": [1, 0, 0], "operation": "new", "body_name": body})),
        (
            "solid.box",
            json!({"length": 20, "width": 20, "height": 20, "corner": [front + 7.0, y - 10.0, -10], "operation": "new", "body_name": tool}),
        ),
        ("solid.move", json!({"bodies": [tool], "axis": [0, 1, 0], "origin": [front + 10.0, y, 0], "angle": "30 deg"})),
        ("solid.combine", json!({"target": body, "tools": [tool], "operation": "cut"})),
    ]
}

/// The slanted bar slid at a wall, its face at x = 10: the bar cannot be read on its faces, so the pair
/// is decided on the solids as before: measured on their meshes, it stops short of 5 by up to their chords.
#[test]
fn a_part_the_faces_cannot_read_stops_on_the_solids() {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 50, "corner": [0, -25, -25]}))]);
    part(&mut s, "Bar", &slanted_bar("Bar", 15.0, 0.0));
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Bar");
    let g = super::ContactGeometry::new(&s).unwrap();
    assert_eq!(g.bodies.iter().filter(|b| b.curved().is_some()).count(), 1, "the wall alone is read");
    run(&mut s, "contact.disable_all", json!({}));
    drive(&mut s, json!(-7));
    assert_eq!(decided(&s), ["solids"]);
    run(&mut s, "joint.drive", json!({"joint": "Joint", "value": 0}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    let (value, stopped) = drive(&mut s, json!(-30));
    assert!(stopped && (-5.0..-4.95).contains(&value), "{value}");
}

/// A carriage of a box (flat), a ball (curved) and the slanted bar (solids) slides at a wall whose face is
/// at x = 10, each in a lane of its own, in one drive: each pair is decided its own way, and whichever is
/// in front stops it, after its near side's distance from the wall: never past, short by the stand-off at
/// most, or by up to its chords for the bar, measured on its meshes.
#[test]
fn a_flat_a_curved_and_a_solid_pair_stop_one_drive_whichever_is_first() {
    for (box_at, ball_at, bar_at, room) in [(17.0, 15.0, 16.0, 0.0), (13.0, 15.0, 16.0, 0.0), (17.0, 15.0, 14.0, 0.05)] {
        let want = 10.0 - f64::min(box_at, f64::min(ball_at, bar_at));
        let mut s = Session::default();
        part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 60, "height": 20, "corner": [0, -10, -10]}))]);
        let mut carriage = vec![
            ("solid.box", json!({"length": 6, "width": 10, "height": 10, "corner": [box_at, -5, -5]})),
            ("solid.sphere", json!({"radius": 5, "center": [ball_at + 5.0, 20, 0], "operation": "new"})),
        ];
        carriage.extend(slanted_bar("Carriage", bar_at, 38.0));
        part(&mut s, "Carriage", &carriage);
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Carriage");
        run(&mut s, "contact.disable_all", json!({}));
        drive(&mut s, json!(-8));
        let mut paths = decided(&s);
        paths.sort_unstable();
        assert_eq!(paths, ["curved", "flat", "solids"], "{box_at} {ball_at} {bar_at}: each pair its own way, all into the wall");
        run(&mut s, "joint.drive", json!({"joint": "Joint", "value": 0}));
        run(&mut s, "contact.enable_sets", json!({"enabled": true}));
        let band = touch(&s);
        let (value, stopped) = drive(&mut s, json!(-30));
        assert!(stopped && value >= want && value < want + 2.1 * band + room, "{box_at} {ball_at} {bar_at}: {value} for {want}");
    }
}

/// A carriage of a ball (curved) and the slanted bar (solids) at a wall whose face is at x = 10, the
/// bar 0.1 behind the ball, so that one sample finds both in the wall. Each comes to rest by its own
/// measure: the ball stops the drive out of the touch band, where the next drive finds both at rest
/// and moves neither.
#[test]
fn a_curved_pair_keeps_its_stand_off_beside_one_measured_on_the_solids() {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 60, "height": 20, "corner": [0, -10, -10]}))]);
    let mut carriage = vec![("solid.sphere", json!({"radius": 5, "center": [20, 0, 0]}))];
    carriage.extend(slanted_bar("Carriage", 15.1, 18.0));
    part(&mut s, "Carriage", &carriage);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Carriage");
    let (band, first) = (touch(&s), drive(&mut s, json!(-30)));
    let bands = (first.0 + 5.0) / band;
    assert!(first.1 && bands > 1.4 && bands < 2.1, "{first:?}, {bands} bands short");
    for to in [-30.0, first.0 - 0.2] {
        assert_eq!(drive(&mut s, json!(to)), (first.0, true), "a drive to {to} stays");
    }
    // One sample does find both.
    run(&mut s, "contact.disable_all", json!({}));
    drive(&mut s, json!(first.0 - 0.2));
    let g = super::ContactGeometry::new(&s).unwrap();
    assert_eq!(g.overlaps(&s, &mut super::Spent::default(), true).unwrap().len(), 2);
}

/// A ball standing half a touch band over a plate: undecided on the faces, clear on the solids. Its gap
/// there is only a lower bound, and it keeps the stand-off all the same: pressed down it is not
/// brought nearer.
#[test]
fn a_curved_pair_within_the_touch_band_is_not_brought_nearer() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5]}))]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [0, 0, 6]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Ball");
    let band = touch(&s);
    run(&mut s, "contact.disable_all", json!({}));
    let (at, _) = drive(&mut s, json!(0.5 * band - 1.0));
    let g = super::ContactGeometry::new(&s).unwrap();
    let found = g.curved_contact((0, 1), &g.frames(&s).unwrap(), &mut super::Spent::default());
    assert_eq!(found, Some(solidcraft_feature_contact::CurvedContact::Undecided), "within the touch band");
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    for _ in 0..2 {
        assert_eq!(drive(&mut s, json!(-8)), (at, true));
    }
}

/// A plate with a countersunk hole (90 degrees) pushed across a screw's cone in it, 0.5 from the hole's
/// at rest, whose axis is turned by a small angle toward the way pushed. The hole's cone meets the
/// screw's lower rim, where the screw is 3 across: at 3.5 + 3 sin - 3 cos of the angle, in the plane of
/// both axes. The plate stops just short of that and stays there however often it is pushed. Where
/// every search on the faces is taken as cut short it stops further off, never past.
#[test]
fn a_screw_turned_by_a_hair_stops_its_plate_short_of_contact() {
    for tilt in [0.0f64, 1e-9, 1e-7, 1e-6, 1e-3] {
        for cut_short in [false, true] {
            let mut s = Session::default();
            let screw = json!({"base": [0, 0, 3], "axis": [tilt, 0, 1], "radius": 3, "top_radius": 6, "height": 3});
            let hole = json!({"radius": 3, "height": 6, "base": [0, 0, -0.5], "operation": "cut"});
            let plate = json!({"length": 40, "width": 40, "height": 6, "corner": [-20, -20, -0.5]});
            part(&mut s, "Screw", &[("solid.cone", screw)]);
            let sink = ("solid.chamfer", json!({"edges": [[3, 0, 5.5]], "distance": 3}));
            part(&mut s, "Plate", &[("solid.box", plate), ("solid.cylinder", hole), sink]);
            jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Screw", "Plate");
            let angle = tilt.det_atan();
            let contact = 3.5 + 3.0 * angle.det_sin() - 3.0 * angle.det_cos();
            super::CUT_SHORT.with(|c| c.set(cut_short));
            let found: Vec<(f64, bool)> = (0..4).map(|_| drive(&mut s, json!(2))).collect();
            super::CUT_SHORT.with(|c| c.set(false));
            assert!(found.iter().all(|(value, stopped)| *stopped && *value < contact), "{tilt:e} {cut_short}: {found:?} for {contact}");
            if cut_short {
                assert!(found[0].0 > 0.1 && found.is_sorted(), "{tilt:e}: nearer with each drive, {found:?}");
            } else {
                assert!(found[0].0 > contact - 3.0 * touch(&s) && found.iter().all(|f| f == &found[0]), "{tilt:e}: {found:?} for {contact}");
            }
        }
    }
}

/// A pair whose search on its faces runs out of steps is asked once whether it overlaps, then left to
/// the solids, and for its gap a few times, then rests: the search is the dear part.
#[test]
fn a_pair_cut_short_is_not_searched_for_ever() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5]}))]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [0, 0, 6]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Ball");
    let g = super::ContactGeometry::new(&s).unwrap();
    let (frames, mut spent) = (g.frames(&s).unwrap(), super::Spent::default());
    super::CUT_SHORT.with(|c| c.set(true));
    let told = [0, 1].map(|_| g.curved_contact((0, 1), &frames, &mut spent).is_some());
    let gaps = [0; 5].map(|_| g.curved_gap((0, 1), &frames, &mut spent).unwrap());
    super::CUT_SHORT.with(|c| c.set(false));
    assert_eq!(told, [true, false]);
    assert!(gaps[..3].iter().all(|g| (g - 0.5).abs() < 1e-8) && gaps[3..] == [0.0, 0.0], "{gaps:?}");
    assert_eq!(spent.curved, 4);
}

/// Checks on curved faces are counted wherever they are made, closing in included, and none is made past
/// the drive's budget: the pair then rests where it is, never stepped by the solids' distance.
#[test]
fn closing_in_counts_its_checks_on_curved_faces() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5]}))]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [0, 0, 6]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Ball");
    run(&mut s, "contact.disable_all", json!({}));
    let g = super::ContactGeometry::new(&s).unwrap();
    let clear = g.frames(&s).unwrap();
    drive(&mut s, json!(-2));
    let (past, mut spent) = (g.frames(&s).unwrap(), super::Spent::default());
    let hits = g.overlaps(&s, &mut spent, true).unwrap();
    assert_eq!((hits.len(), spent.curved), (1, 1));
    assert!(!g.at_rest(&clear, &past, &hits, &mut spent).unwrap());
    assert_eq!(spent.curved, 2);
    let mut placed = vec![None; g.bodies.len()];
    let mut gap = |spent: &mut super::Spent| g.gap(&hits[0], None, &clear, false, &mut placed, spent).unwrap();
    let (on_faces, stands_off) = gap(&mut spent);
    assert!(stands_off && (on_faces - 1.0).abs() < 1e-8 && spent.curved == 3, "{on_faces}");
    spent.curved = super::MAX_CURVED;
    assert_eq!((gap(&mut spent), spent.curved), ((0.0, true), super::MAX_CURVED));
    assert!(g.at_rest(&clear, &past, &hits, &mut spent).unwrap());
}

/// A ball resting on a plate, touching it at one point: undecided on the faces there, the solids find
/// no overlap. It is stopped where it stands when pressed in, lifts off freely, and comes back to rest
/// out of the touch band.
#[test]
fn a_ball_touching_a_plate_lifts_off_but_does_not_go_in() {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5]}))]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [0, 0, 5]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Ball");
    assert_eq!(decided(&s), ["solids"], "touching: left to the solids");
    assert_eq!(drive(&mut s, json!(-1)), (0.0, true));
    assert_eq!(drive(&mut s, json!(5)), (5.0, false));
    let band = touch(&s);
    let (value, stopped) = drive(&mut s, json!(-8));
    assert!(stopped && value / band > 1.4 && value / band < 2.1, "{value}");
}

/// A design of flat parts is decided on their outlines alone: no body is read on its curved faces, where
/// they stop on each other and are driven on again. (A ball's design reads both of its bodies.)
#[test]
fn flat_parts_are_not_read_on_their_curved_faces() {
    let read = |s: &Session| super::ContactGeometry::new(s).unwrap().bodies.iter().filter(|b| b.curved.get().is_some()).count();
    let mut across = Session::default();
    let hole = json!({"radius": 2, "height": 40, "base": [20, -5, 5], "axis": [0, 1, 0], "operation": "cut"});
    part(&mut across, "Plate", &[("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})), ("solid.cylinder", hole)]);
    part(&mut across, "Pin", &[("solid.cylinder", json!({"radius": 0.5, "height": 2, "base": [20, 15, 4]}))]);
    jointed(&mut across, "slider", [0.0, 0.0, 1.0], "Plate", "Pin");
    let mut post = Session::default();
    part(&mut post, "Post", &[("solid.cylinder", json!({"radius": 10, "height": 10, "base": [70, 70, 0]}))]);
    arm(&mut post, 0.0);
    jointed(&mut post, "revolute", [0.0, 0.0, 1.0], "Post", "Arm");
    let mut ball = Session::default();
    part(&mut ball, "Plate", &[("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5]}))]);
    part(&mut ball, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [0, 0, 10]}))]);
    jointed(&mut ball, "slider", [0.0, 0.0, -1.0], "Plate", "Ball");
    for (mut s, to, want) in [(across, json!(3), 0), (post, json!("80 deg"), 0), (ball, json!(8), 2)] {
        for _ in 0..2 {
            assert!(drive(&mut s, to.clone()).1, "{to}");
        }
        assert_eq!(read(&s), want, "{to}");
    }
}

/// A bar on a hinge at the origin, about z, on a grounded base, a rib (20 to 250 along x, 2 wide)
/// fillet-welded onto the bar's top, and a grounded post (5 x 30, its near face at y = 200) that the
/// rib reaches and the bar does not. Contact sets are on, with none made.
fn rib_welded_to_a_hinged_bar() -> Session {
    rib_welded_to_a_bar_hinged_by("Bar:1")
}

/// The same with the hinge on `hinged`: the bar, or `Frame:1`, a component that the bar is then made in.
fn rib_welded_to_a_bar_hinged_by(hinged: &str) -> Session {
    let mut s = Session::default();
    for (name, corner, size) in [
        ("Base", [-150.0, -150.0, -5.0], [300, 300, 5]),
        ("Bar", [-5.0, -5.0, 0.0], [70, 10, 8]),
        ("Rib", [20.0, -1.0, 8.0], [230, 2, 20]),
        ("Post", [-2.5, 200.0, 0.0], [5, 30, 40]),
    ] {
        let solid = ("solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name}));
        if name == "Bar" && hinged != "Bar:1" {
            run(&mut s, "component.activate", json!({"component": 0}));
            for inside in ["Frame", name] {
                run(&mut s, "component.create", json!({"name": inside, "grounded": false}));
                run(&mut s, "component.activate", json!({"component": inside}));
            }
            run(&mut s, solid.0, solid.1);
        } else {
            part(&mut s, name, &[solid]);
        }
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    for name in ["Base:1", "Post:1"] {
        run(&mut s, "occurrence.ground", json!({"occurrence": name, "grounded": true}));
    }
    let at = json!({"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base:1", "b": hinged, "at": at, "name": "Joint"}));
    fillet_weld(&mut s, ("Bar", [0.0, 0.0, 1.0], [35.0, -3.0, 8.0]), ("Rib", [0.0, -1.0, 0.0], [35.0, -1.0, 18.0]));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    s
}

/// A fillet weld between two faces, each given by its body, its normal and a point on it.
fn fillet_weld(s: &mut Session, a: (&str, [f64; 3], [f64; 3]), b: (&str, [f64; 3], [f64; 3])) {
    let world = s.world_state().unwrap();
    let face = |(name, n, p): (&str, [f64; 3], [f64; 3])| {
        let body = &world.body(name).unwrap_or_else(|| panic!("no {name}")).body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face(a), face(b)];
    run(s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 1}, "picks": {"line": line}}));
}

/// Where the point `p` of `name`, as built, is now.
fn now_at(s: &Session, name: &str, p: [f64; 3]) -> Vec3 {
    apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, occurrence(s, name)), p.into())
}

/// The angle at which the rib's leading side, 1 off its middle line, meets the post's near edge at
/// (2.5, 200): 88.997 deg.
fn rib_meets_post() -> f64 {
    200_f64.det_atan2(2.5) - (1.0 / 200_f64.det_hypot(2.5)).det_asin()
}

/// #43799: with contact sets on, a part welded to the one a drive or a drag turns goes with it.
#[test]
fn a_welded_part_goes_with_a_driven_or_dragged_one_with_contact_sets_on() {
    let turned = Vec3::new(125.0, 125.0 * 3_f64.sqrt(), 18.0);
    let mut s = rib_welded_to_a_hinged_bar();
    let (angle, stopped) = drive(&mut s, json!("60 deg"));
    assert!(!stopped && (angle - 60_f64.to_radians()).abs() < 1e-9, "{angle}");
    let end = now_at(&s, "Rib", [250.0, 0.0, 18.0]);
    assert!((end - turned).len() < 1e-6, "driven: {end:?}");

    let mut s = rib_welded_to_a_hinged_bar();
    let to = [32.5, 32.5 * 3_f64.sqrt(), 4.0];
    let reply = run(&mut s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 4], "point": to}));
    assert!(reply["error_mm"].as_f64().unwrap() < 1e-3, "{reply}");
    let end = now_at(&s, "Rib", [250.0, 0.0, 18.0]);
    assert!((end - turned).len() < 1e-2, "dragged: {end:?}");
}

/// The welded rib and the post in a contact set: a drive or a drag of the bar stops where the rib
/// meets the post. A full turn, which would bring the rib back to where it started, stops there too.
#[test]
fn a_part_welded_to_a_driven_one_stops_it_at_its_contact() {
    let want = rib_meets_post();
    assert!((want.to_degrees() - 88.997_4).abs() < 1e-4, "{}", want.to_degrees());
    for to in ["90 deg", "360 deg"] {
        let mut s = rib_welded_to_a_hinged_bar();
        run(&mut s, "contact.create", json!({"occurrences": ["Rib:1", "Post:1"]}));
        let (angle, stopped) = drive(&mut s, json!(to));
        let gap = (want - angle) * 200.0;
        assert!(stopped && gap > -1e-6 && gap < 2e-3, "to {to}: {} deg, {gap} mm short", angle.to_degrees());
    }
    let mut s = rib_welded_to_a_hinged_bar();
    run(&mut s, "contact.create", json!({"occurrences": ["Rib:1", "Post:1"]}));
    let to = [-32.5, 32.5 * 3_f64.sqrt(), 4.0];
    let reply = run(&mut s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 4], "point": to}));
    assert!(reply["stopped_by_contact"].is_object(), "{reply}");
    let angle = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    let gap = (want - angle) * 200.0;
    assert!(gap > -1e-6 && gap < 2e-3, "dragged: {} deg, {gap} mm short", angle.to_degrees());
}

/// #44377: with the bar made inside the hinged component, the rib is stopped at the post as without that
/// component, on a drive to either end, on a full turn and on a drag of the bar.
#[test]
fn a_part_welded_to_one_inside_a_driven_component_stops_it_at_its_contact() {
    let want = rib_meets_post();
    for to in ["60 deg", "90 deg", "360 deg"] {
        let ends = ["Bar:1", "Frame:1"].map(|hinged| {
            let mut s = rib_welded_to_a_bar_hinged_by(hinged);
            run(&mut s, "contact.create", json!({"occurrences": ["Rib:1", "Post:1"]}));
            let (angle, stopped) = drive(&mut s, json!(to));
            let rib = now_at(&s, "Rib", [250.0, 0.0, 0.0]);
            assert!((rib - Vec3::new(250.0 * angle.det_cos(), 250.0 * angle.det_sin(), 0.0)).len() < 1e-6, "{hinged} to {to}: {rib:?}");
            (angle, stopped)
        });
        assert_eq!(ends[1].1, to != "60 deg", "to {to}");
        assert!(ends[0].1 == ends[1].1 && (ends[0].0 - ends[1].0).abs() < 1e-5, "to {to}: {ends:?}");
    }
    let mut s = rib_welded_to_a_bar_hinged_by("Frame:1");
    run(&mut s, "contact.create", json!({"occurrences": ["Rib:1", "Post:1"]}));
    let to = [-32.5, 32.5 * 3_f64.sqrt(), 4.0];
    let reply = run(&mut s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 4], "point": to}));
    assert!(reply["stopped_by_contact"].is_object(), "{reply}");
    let angle = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    let gap = (want - angle) * 200.0;
    assert!(gap > -1e-6 && gap < 2e-3, "dragged: {} deg, {gap} mm short", angle.to_degrees());
}

/// A bar also welded to the grounded base is held: a drive leaves every part where it leaves it with
/// contact sets off, which is where it was.
#[test]
fn a_bar_welded_to_the_ground_is_held_with_contact_sets_on_as_with_them_off() {
    let mut ends = Vec::new();
    for enabled in [false, true] {
        let mut s = rib_welded_to_a_hinged_bar();
        fillet_weld(&mut s, ("Base", [0.0, 0.0, 1.0], [35.0, -20.0, 0.0]), ("Bar", [0.0, -1.0, 0.0], [35.0, -5.0, 4.0]));
        run(&mut s, "contact.enable_sets", json!({"enabled": enabled}));
        let reply = s.execute("joint.drive", &json!({"joint": "Joint", "value": "60 deg"})).map_err(|e| e.to_string());
        let (bar, rib) = (now_at(&s, "Bar", [65.0, 0.0, 4.0]), now_at(&s, "Rib", [250.0, 0.0, 18.0]));
        assert!((bar - Vec3::new(65.0, 0.0, 4.0)).len() < 1e-6, "sets {enabled}: {bar:?} {reply:?}");
        assert!((rib - Vec3::new(250.0, 0.0, 18.0)).len() < 1e-6, "sets {enabled}: {rib:?} {reply:?}");
        ends.push(reply.map(|r| r["moved"].clone()));
    }
    assert_eq!(ends[0], ends[1]);
}

/// Two boxes welded to each other 5 m from the hinge, joined to nothing, grounded or not, ask a turn of
/// the bar for no more positions than the design without them, and leave it where it was.
#[test]
fn a_welded_pair_far_away_does_not_slow_a_drive() {
    let turn = |pair: Option<bool>| {
        let mut s = rib_welded_to_a_hinged_bar();
        if let Some(grounded) = pair {
            for (name, z) in [("Foot", 5000.0), ("Block", 5010.0)] {
                let size = if name == "Foot" { 40.0 } else { 10.0 };
                let corner = [5000.0 - size / 2.0, 5000.0 - size / 2.0, z];
                part(&mut s, name, &[("solid.box", json!({"corner": corner, "length": size, "width": size, "height": 10, "body_name": name}))]);
                run(&mut s, "component.activate", json!({"component": 0}));
                run(&mut s, "occurrence.ground", json!({"occurrence": format!("{name}:1"), "grounded": grounded}));
            }
            fillet_weld(&mut s, ("Foot", [0.0, 0.0, 1.0], [5000.0, 4990.0, 5010.0]), ("Block", [0.0, -1.0, 0.0], [5000.0, 4995.0, 5015.0]));
            assert_eq!(s.doc.weld_joints(&s.model.state(), &[]).len(), 2, "the rib's and the pair's");
        }
        run(&mut s, "contact.enable_all", json!({}));
        let (checked, even, reply) = checks_of(&mut s, "Joint", 60.0);
        (checked, even, reply["values"].clone(), reply["stopped_by_contact"].clone())
    };
    let alone = turn(None);
    assert!(alone.3.is_null() && alone.0 > 0, "{alone:?}");
    for grounded in [true, false] {
        assert_eq!(turn(Some(grounded)), alone, "grounded: {grounded}");
    }
}

/// A slider along x past `posts` grounded posts beside its way, with a part inside it standing on it, and a
/// last post in its way; one post is a part of a holder that is turned and moved. All are one contact set, and
/// the slider's joint is "Joint".
fn a_slider_past_a_row_of_posts(posts: usize) -> Session {
    let mut s = Session::default();
    let end = 15.0 + 12.0 * posts as f64;
    let mut set = Vec::new();
    // Turned a quarter turn about z and moved, the holder has its post beside the others.
    let inside = block([12.0, -5.0, 0.0], [16.0, -1.0, 10.0], "new");
    part(&mut s, "Holder", &[("component.create", json!({"name": "Held post"})), inside]);
    let holder = occurrence(&s, "Holder");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "axis": [0, 0, 1], "angle": "90 deg", "translate": [4, 0, 0]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": true}));
    set.push(json!(holder));
    for i in 0..=posts {
        let (name, x) = (format!("Post{i}"), 15.0 + 12.0 * i as f64);
        let y = if i == posts { 5.0 } else { [10.2, 11.0, 12.0][i % 3] };
        part(&mut s, &name, &[block([x, y, 0.0], [x + 4.0, y + 4.0, 10.0], "new")]);
        let id = occurrence(&s, &name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
        set.push(json!(id));
    }
    let tip = block([2.0, 2.0, 10.0], [8.0, 8.0, 14.0], "new");
    part(&mut s, "Slider", &[block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0], "new"), ("component.create", json!({"name": "Tip"})), tip]);
    set.push(json!(occurrence(&s, "Slider")));
    run(&mut s, "component.activate", json!({"component": 0}));
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slider", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": set}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Joint", "value": end}));
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    run(&mut s, "joint.drive", json!({"joint": "Joint", "value": 0}));
    s
}

/// In `s`, a slider "Runner" 10 long on "Joint" along x from 0, `posts` grounded posts 12 apart beside its way,
/// and a grounded "Gate" across it from the parameter `gate`, all in the contact set "Way".
fn a_runner_to_a_gate(s: &mut Session, posts: usize, gate: f64) {
    run(s, "parameters.add", json!({"name": "gate", "expression": format!("{gate} mm")}));
    let mut names = Vec::new();
    for i in 0..posts {
        let (name, x) = (format!("Post{i}"), 15.0 + 12.0 * i as f64);
        part(s, &name, &[block([x, [10.2, 11.0, 12.0][i % 3], 0.0], [x + 4.0, 16.0, 10.0], "new")]);
        names.push(name);
    }
    let gate = json!({"length": 4, "width": 10, "height": 10, "corner": ["gate", 0, 0], "operation": "new", "name": "Gate box"});
    part(s, "Gate", &[("solid.box", gate)]);
    names.push("Gate".into());
    for name in &names {
        let id = occurrence(s, name);
        run(s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
    }
    part(s, "Runner", &[block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0], "new")]);
    names.push("Runner".into());
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Runner", "at": at, "name": "Joint"}));
    run(s, "contact.create", json!({"occurrences": names, "name": "Way"}));
    run(s, "contact.enable_sets", json!({"enabled": true}));
}

/// Two sessions, one with `apart` done to it before each drive: a runner driven to a gate and back after each way
/// the design can change between two drives: a parameter, a feature, a body more, the set's members, the set off
/// and on, a part suppressed and back, the joint's limits, a part moved by hand, a part named otherwise, undo and
/// redo, the design opened again, and another design in its place. Each time the positions checked and placed,
/// the pairs measured, the replies and the designs are the same to the last bit, and the runner stops where the
/// changed design has it stop.
fn same_drives_through_changes(apart: impl Fn(&mut Session)) {
    use super::counts;
    let posts = 12;
    let saved = std::cell::RefCell::new(String::new());
    let make = || {
        let mut s = Session::default();
        a_runner_to_a_gate(&mut s, posts, 160.0);
        s
    };
    type Change<'a> = Box<dyn Fn(&mut Session) + 'a>;
    fn does(command: &'static str, p: Value) -> Change<'static> {
        Box::new(move |s| drop(run(s, command, p.clone())))
    }
    let all: Vec<String> = (0..posts).map(|i| format!("Post{i}")).chain(["Gate".into(), "Runner".into()]).collect();
    let without: Vec<&String> = all.iter().filter(|name| *name != "Gate").collect();
    let moved_by_hand = |s: &mut Session| {
        let post = occurrence(s, "Post4");
        run(s, "occurrence.ground", json!({"occurrence": post, "grounded": false}));
        run(s, "occurrence.move", json!({"occurrence": post, "translate": [0, -6, 0]}));
        run(s, "occurrence.ground", json!({"occurrence": post, "grounded": true}));
    };
    let body_more = |s: &mut Session| {
        run(s, "component.activate", json!({"component": "Post6"}));
        run(
            s,
            "solid.box",
            json!({"length": 4, "width": 20, "height": 4, "corner": [87, 0, 0], "operation": "new", "body_name": "Bar", "name": "Bar"}),
        );
        run(s, "component.activate", json!({"component": 0}));
    };
    let far = 400.0;
    // Where the runner stops after each change.
    let changes: Vec<(&str, Change, f64)> = vec![
        ("nothing", Box::new(|_| {}), 150.0),
        ("saved", Box::new(|s| *saved.borrow_mut() = s.doc.to_json()), 150.0),
        ("a parameter", does("parameters.change", json!({"name": "gate", "expression": "140 mm"})), 130.0),
        ("a feature", does("timeline.edit", json!({"feature": "Gate box", "set": {"width": 12}})), 130.0),
        ("a body more", Box::new(body_more), 77.0),
        ("a body less", does("timeline.suppress", json!({"feature": "Bar", "suppressed": true})), 130.0),
        ("the body back", does("timeline.suppress", json!({"feature": "Bar", "suppressed": false})), 77.0),
        ("the body gone", does("timeline.delete", json!({"feature": "Bar"})), 130.0),
        ("a member less", does("contact.edit", json!({"set": "Way", "occurrences": without})), far),
        ("the member back", does("contact.edit", json!({"set": "Way", "occurrences": all})), 130.0),
        ("the set off", does("contact.edit", json!({"set": "Way", "suppressed": true})), far),
        ("the set on", does("contact.edit", json!({"set": "Way", "suppressed": false})), 130.0),
        ("sets off", does("contact.enable_sets", json!({"enabled": false})), far),
        ("sets on", does("contact.enable_sets", json!({"enabled": true})), 130.0),
        ("a limit", does("joint.limits", json!({"joint": "Joint", "min": 0, "max": 60})), 60.0),
        ("a limit further on", does("joint.limits", json!({"joint": "Joint", "min": 0, "max": 500})), 130.0),
        ("a part moved by hand", Box::new(moved_by_hand), 53.0),
        (
            "a part named otherwise",
            Box::new(|s| {
                let id = occurrence(s, "Post4");
                s.doc_mut().occurrences.iter_mut().find(|o| o.id == id).unwrap().name = "Stub".into();
            }),
            53.0,
        ),
    ];
    let state = |s: &Session| {
        let placed: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform.map(|row| row.map(f64::to_bits)))).collect();
        (s.doc.to_json(), placed, rail(s, "Joint").to_bits(), s.revision, s.undo.len())
    };
    fn rail(s: &Session, joint: &str) -> f64 {
        s.doc.assembly.joints.iter().find(|j| j.name == joint).unwrap().values[0]
    }
    let count = || (counts::take_checked(), counts::take_middles(), counts::take_narrowed(), counts::take_stretches(), counts::take_rests());
    let (mut shared, mut own) = (make(), make());
    // Both from the same start, driven on from where each ended and back: where the first drive ends.
    let mut drives = |what: &str, change: &dyn Fn(&mut Session)| {
        let mut ends = Vec::new();
        let mut go = |s: &mut Session, own: bool| {
            change(s);
            count();
            let mut out = Vec::new();
            for to in [20.0, far, far, 30.0, 0.0] {
                if own {
                    apart(s);
                }
                out.push(s.execute("joint.drive", &json!({"joint": "Joint", "value": to})).map(|r| r.to_string()).map_err(|e| e.to_string()));
                if to == far {
                    ends.push(rail(s, "Joint"));
                }
            }
            (out, count(), state(s))
        };
        assert_eq!(go(&mut shared, false), go(&mut own, true), "{what}");
        ends[0]
    };
    for (what, change, stop) in &changes {
        let end = drives(what, change);
        assert!((end - stop).abs() < 1e-3, "{what}: {end}");
    }
    // Back through the drives and the changes among them, and on again.
    for (what, command, times) in [("undone", "edit.undo", 30), ("undone further", "edit.undo", 25), ("undone, then done again", "edit.undo", 9)] {
        let end = drives(what, &|s| {
            for _ in 0..times {
                run(s, command, json!({}));
            }
            if what.ends_with("again") {
                (0..6).for_each(|_| drop(run(s, "edit.redo", json!({}))));
            }
        });
        assert!(end > 50.0, "{what}: {end}");
    }
    let end = drives("opened again", &|s| *s.doc_mut() = solidcraft_doc::Document::from_json(&saved.borrow()).unwrap());
    assert!((end - 150.0).abs() < 1e-3, "{end}");
    let end = drives("another design", &|s| {
        run(s, "file.new", json!({"name": "Next"}));
        a_runner_to_a_gate(s, posts, 100.0);
    });
    assert!((end - 90.0).abs() < 1e-3, "{end}");
}

/// Drives of a design that shares its features with the ones it was copied from go as those of a design that has
/// its own, copied and compared feature by feature.
#[test]
fn drives_of_designs_that_share_their_features_are_as_without() {
    same_drives_through_changes(|s| {
        let apart = s.doc.features.to_vec();
        s.doc_mut().features = apart.into();
    });
}

/// The steps of a drag hold one list of features between them, the design's as before the first: none copies
/// it, nor does undoing one. A feature edited or suppressed, and a feature more, make a list of their own, and
/// what is undone has the one it had.
#[test]
fn the_steps_of_a_drag_share_the_features_of_the_design() {
    let mut s = a_slider_past_a_row_of_posts(4);
    let first = s.doc.features.clone();
    let from = s.undo.len();
    for value in [12, 30, 5, 41] {
        drive(&mut s, json!(value));
        run(&mut s, "joint.reach", json!({"occurrence": "Slider", "point": [value, 0, 0], "quiet": true}));
        assert!(s.doc.features.shared_with(&first), "{value}");
    }
    assert!(s.undo.len() > from);
    assert!(s.undo[from..].iter().all(|step| step.doc.features.shared_with(&first)));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.features.shared_with(&first));
    let id = s.doc.features[0].id;
    for (command, params) in [
        ("timeline.suppress", json!({"feature": id, "suppressed": true})),
        ("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [90, 90, 0], "operation": "new"})),
        ("timeline.delete", json!({"feature": id})),
    ] {
        run(&mut s, command, params);
        assert!(!s.doc.features.shared_with(&first), "{command}");
        assert!(s.doc.features != first, "{command}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.features == first, "{command}");
    }
}

/// Drives of a design that shares its components with the ones it was copied from go as those of a design that has
/// its own, copied and compared one by one.
#[test]
fn drives_of_designs_that_share_their_components_are_as_without() {
    same_drives_through_changes(|s| {
        let apart = s.doc.components.to_vec();
        s.doc_mut().components = apart.into();
    });
}

/// The steps of a drag hold one list of components between them, the design's as before the first: none copies
/// it, nor does undoing one. A component renamed, and one more, make a list of their own, and what is undone has
/// the one it had.
#[test]
fn the_steps_of_a_drag_share_the_components_of_the_design() {
    let mut s = a_slider_past_a_row_of_posts(4);
    let first = s.doc.components.clone();
    let from = s.undo.len();
    for value in [12, 30, 5, 41] {
        drive(&mut s, json!(value));
        run(&mut s, "joint.reach", json!({"occurrence": "Slider", "point": [value, 0, 0], "quiet": true}));
        assert!(s.doc.components.shared_with(&first), "{value}");
    }
    assert!(s.undo.len() > from);
    assert!(s.undo[from..].iter().all(|step| step.doc.components.shared_with(&first)));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.components.shared_with(&first));
    let id = first[0].id;
    for (command, params) in [("component.rename", json!({"component": id, "name": "Other"})), ("component.create", json!({"name": "One more"}))] {
        run(&mut s, command, params);
        assert!(!s.doc.components.shared_with(&first), "{command}");
        assert!(s.doc.components != first, "{command}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.components == first, "{command}");
    }
}

/// A chain of `links` flat bars hinged end to end about z on a grounded base, zigzag along x, every other
/// one on a level above the rest, and a grounded wall across x at `wall`: the links and the wall are a
/// contact set. The first hinge is "Joint".
fn a_chain(links: usize, wall: f64) -> Session {
    let (along, up) = (20.0 * 70_f64.to_radians().det_cos(), 20.0 * 70_f64.to_radians().det_sin());
    let pin = |i: usize| [along * i as f64, if i.is_multiple_of(2) { 0.0 } else { up }];
    let mut s = Session::default();
    part(&mut s, "Base", &[block([-8.0, -8.0, -6.0], [8.0, 8.0, -1.0], "new")]);
    part(&mut s, "Wall", &[block([wall, -60.0, 0.0], [wall + 5.0, 60.0, 9.0], "new")]);
    for name in ["Base", "Wall"] {
        let id = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
    }
    let mut set = vec!["Wall".to_string()];
    for i in 0..links {
        let (name, z) = (format!("Link{i}"), if i.is_multiple_of(2) { 0 } else { 5 });
        let sketch = json!({"plane": "XY", "offset": z, "name": format!("{name} sketch")});
        let slot = json!({"p0": pin(i), "p1": pin(i + 1), "width": 6});
        let body = json!({"distance": 4, "operation": "new", "body_name": name});
        part(
            &mut s,
            &name,
            &[("sketch.create", sketch), ("sketch.slot.center_to_center", slot), ("sketch.finish", json!({})), ("solid.extrude", body)],
        );
        let (before, hinge) = if i == 0 { ("Base".to_string(), "Joint".to_string()) } else { (format!("Link{}", i - 1), format!("Hinge{i}")) };
        let [x, y] = pin(i);
        let at = json!({"occurrence": before, "point": [x, y, 0], "z": [0, 0, 1]});
        run(&mut s, "joint.as_built", json!({"type": "revolute", "a": before, "b": name, "at": at, "name": hinge}));
        set.push(name);
    }
    run(&mut s, "contact.create", json!({"occurrences": set}));
    s
}

/// A drag of the end of [`a_chain`] of `links` links by `by` from where it is built.
fn end_of_chain(links: usize, by: [f64; 2]) -> (&'static str, Value) {
    let x = 20.0 * 70_f64.to_radians().det_cos() * links as f64;
    let y = if links.is_multiple_of(2) { 0.0 } else { 20.0 * 70_f64.to_radians().det_sin() };
    let point = json!([x + by[0], y + by[1], 0]);
    ("joint.reach", json!({"occurrence": format!("Link{}", links - 1), "at": [x, y, 0], "point": point, "continuous": true}))
}

/// A slider along x past `posts` grounded posts beside its way, with a part inside it standing on it, and a
/// last post in its way; one post is a part of a holder that is turned and moved. With `copies`, a post has
/// a component-pattern copy and the slider a mirror image that follows it. All are one contact set, and the
/// slider's joint is "Joint".
fn a_slider_past_posts_and_copies(posts: usize, copies: bool) -> Session {
    let mut s = Session::default();
    let end = 15.0 + 12.0 * posts as f64;
    let mut set = Vec::new();
    // Turned a quarter turn about z and moved, the holder has its post beside the others.
    let inside = block([12.0, -5.0, 0.0], [16.0, -1.0, 10.0], "new");
    part(&mut s, "Holder", &[("component.create", json!({"name": "Held post"})), inside]);
    let holder = occurrence(&s, "Holder");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "axis": [0, 0, 1], "angle": "90 deg", "translate": [4, 0, 0]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": true}));
    set.push(json!(holder));
    for i in 0..=posts {
        let (name, x) = (format!("Post{i}"), 15.0 + 12.0 * i as f64);
        let y = if i == posts { 5.0 } else { [10.2, 11.0, 12.0][i % 3] };
        part(&mut s, &name, &[block([x, y, 0.0], [x + 4.0, y + 4.0, 10.0], "new")]);
        let id = occurrence(&s, &name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
        set.push(json!(id));
    }
    let tip = block([2.0, 2.0, 10.0], [8.0, 8.0, 14.0], "new");
    part(&mut s, "Slider", &[block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0], "new"), ("component.create", json!({"name": "Tip"})), tip]);
    set.push(json!(occurrence(&s, "Slider")));
    run(&mut s, "component.activate", json!({"component": 0}));
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slider", "at": at, "name": "Joint"}));
    if copies {
        let known: BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Post0"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
        run(&mut s, "component.mirror", json!({"components": ["Slider"], "plane": "XZ"}));
        let made: Vec<Value> = s.doc.occurrences.iter().filter(|o| o.parent == 0 && !known.contains(&o.id)).map(|o| json!(o.id)).collect();
        assert_eq!((made.len(), s.doc.assembly.mirrors.len()), (2, 1));
        set.extend(made);
    }
    run(&mut s, "contact.create", json!({"occurrences": set}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Joint", "value": end}));
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    run(&mut s, "joint.drive", json!({"joint": "Joint", "value": 0}));
    s
}

/// With `switch` on and off, a slider past posts (parts inside parts among them; with a copy and a mirror
/// image too), a chain dragged by its end and turned about its first hinge, and a linkage swung clear of a
/// wall and onto it are placed at the same positions and give the same replies, designs, joint values,
/// placements and moves, to the last bit.
fn same_drives_on_and_off(switch: impl Fn(bool)) {
    type Drives = Vec<(&'static str, Value)>;
    let to = |value: Value| ("joint.drive", json!({"joint": "Joint", "value": value}));
    let slides = vec![to(json!(12)), to(json!(40)), to(json!(3)), to(json!(200)), to(json!(201)), to(json!(-20))];
    let pull = |x: f64| {
        let point = json!([x, 3, 5]);
        ("joint.reach", json!({"occurrence": "Slider", "at": [0, 0, 5], "point": point, "continuous": true}))
    };
    let swings = vec![to(json!("40 deg")), to(json!("0 deg")), to(json!("-30 deg")), to(json!("40 deg"))];
    let mut chained: Drives = [[-2.0, 0.0], [-4.0, 3.0], [6.0, 0.0], [12.0, 2.0], [-8.0, 0.0]].map(|by| end_of_chain(6, by)).to_vec();
    chained.extend([to(json!("4 deg")), to(json!("-3 deg"))]);
    let wall = 20.0 * 70_f64.to_radians().det_cos() * 6.0 + 6.0;
    let mut first_pulled = slides.clone();
    first_pulled.insert(0, pull(30.0));
    let cases: Vec<(&str, Box<dyn Fn() -> Session>, Drives)> = vec![
        ("a slider past posts", Box::new(|| a_slider_past_posts_and_copies(5, false)), first_pulled),
        ("a slider past posts, with copies", Box::new(|| a_slider_past_posts_and_copies(5, true)), slides),
        ("a chain", Box::new(move || a_chain(6, wall)), chained),
        ("a linkage", Box::new(|| parallelogram_toward_a_wall(60.0)), swings),
    ];
    let state = |s: &Session| {
        let values: Vec<_> = s.doc.assembly.joints.iter().map(|j| (j.id, j.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect();
        let placed: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform.map(|row| row.map(f64::to_bits)))).collect();
        let moves = format!("{:?}", (&s.pending_moves, &s.exploded, &s.pending_move_records));
        (s.doc.to_json(), values, placed, moves, s.revision, s.doc_revision(), s.undo.len())
    };
    for (what, make, drives) in cases {
        let (mut on, mut off) = (make(), make());
        let mut stops = 0;
        for (command, p) in drives {
            let go = |s: &mut Session, with: bool| {
                switch(with);
                let out = super::counts::way_of(|| run(s, command, p.clone()).to_string());
                switch(true);
                out
            };
            let ((way, reply), (way_off, reply_off)) = (go(&mut on, true), go(&mut off, false));
            assert!(way.len() > 2, "{what}: {p}");
            assert_eq!(way, way_off, "{what}: {p}");
            assert_eq!(reply, reply_off, "{what}: {p}");
            assert_eq!(state(&on), state(&off), "{what}: {p}");
            stops += usize::from(reply.contains("\"stopped_by_contact\":{"));
        }
        assert!(stops > 0, "{what}");
    }
}

/// A block resting on a plate, joined to it by a slider along z, the two a contact set.
fn block_on_plate() -> Session {
    let mut s = Session::default();
    part(&mut s, "Plate", &[("solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}))]);
    part(&mut s, "Block", &[("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 40, 10]}))]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Block");
    s
}

/// With `switch` on and off, a slider and an arm past posts, a chain, a linkage, and a block pressed again and again into
/// what it rests on, on outlines and on curved faces, dragged and driven from where the drive before left them:
/// the positions placed, what each drive used of its budgets, the replies or refusals, the joints' values and the
/// placements are the same to the last bit, each drive allowed a few positions or as many as it needs.
fn same_drives_within_budgets_on_and_off(switch: impl Fn(bool)) {
    use super::counts;
    let to = |value: Value| ("joint.drive", json!({"joint": "Joint", "value": value}));
    let pull = |part: &str, at: [f64; 3], point: [f64; 3]| ("joint.reach", json!({"occurrence": part, "at": at, "point": point, "continuous": true}));
    let slide = |x: f64| pull("Slider", [0.0, 0.0, 5.0], [x, 3.0, 5.0]);
    let press = |z: f64| pull("Block", [40.0, 40.0, 10.0], [40.0, 40.0, z]);
    let wall = 20.0 * 70_f64.to_radians().det_cos() * 6.0 + 6.0;
    let mut chained = [[-2.0, 0.0], [6.0, 0.0], [12.0, 2.0], [12.5, 2.0], [13.0, 1.0], [-8.0, 0.0]].map(|by| end_of_chain(6, by)).to_vec();
    chained.extend([to(json!("4 deg")), to(json!("-3 deg"))]);
    type Case = (&'static str, Box<dyn Fn() -> Session>, Vec<(&'static str, Value)>);
    let cases: Vec<Case> = vec![
        (
            "a slider past posts",
            Box::new(|| a_slider_past_posts_and_copies(8, false)),
            vec![
                slide(1.0),
                slide(30.0),
                slide(95.0),
                slide(200.0),
                slide(201.0),
                slide(200.5),
                slide(60.0),
                to(json!(300)),
                to(json!(301)),
                to(json!(4)),
            ],
        ),
        (
            "an arm turned past posts",
            Box::new(an_arm_among_posts),
            ["6 deg", "7 deg", "20 deg", "44 deg", "70 deg", "71 deg", "70 deg", "30 deg", "0 deg"].map(|v| to(json!(v))).to_vec(),
        ),
        ("a chain", Box::new(move || a_chain(6, wall)), chained),
        (
            "a linkage",
            Box::new(|| parallelogram_toward_a_wall(60.0)),
            ["40 deg", "0 deg", "-30 deg", "-31 deg", "-30 deg", "40 deg"].map(|v| to(json!(v))).to_vec(),
        ),
        (
            "a block pressed on a plate",
            Box::new(block_on_plate),
            vec![press(8.0), press(7.0), to(json!(-20)), to(json!(-5)), to(json!(5)), press(2.0), press(1.0)],
        ),
        (
            "a ball pressed on a wall",
            Box::new(a_ball_before_a_wall),
            vec![to(json!(-30)), to(json!(-31)), to(json!(-30)), to(json!(-1)), to(json!(-9))],
        ),
    ];
    let state = |s: &Session| {
        let values: Vec<_> = s.doc.assembly.joints.iter().map(|j| (j.id, j.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect();
        let placed: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform.map(|row| row.map(f64::to_bits)))).collect();
        (s.doc.to_json(), values, placed, s.revision, s.undo.len())
    };
    for (what, make, drives) in cases {
        let mut ended = BTreeSet::new();
        for allowed in [Some(2), Some(6), None] {
            let (mut on, mut off) = (make(), make());
            for (command, p) in &drives {
                let go = |s: &mut Session, with: bool| {
                    switch(with);
                    counts::checks(allowed);
                    counts::take_spent();
                    let out = counts::way_of(|| s.execute(command, p).map(|r| r.to_string()).map_err(|e| e.to_string()));
                    counts::checks(None);
                    switch(true);
                    (out, counts::take_spent())
                };
                let (((way, reply), used), ((way_off, reply_off), used_off)) = (go(&mut on, true), go(&mut off, false));
                assert_eq!(way, way_off, "{what}, {allowed:?}: {p}");
                assert_eq!(used, used_off, "{what}, {allowed:?}: {p}");
                assert_eq!(reply, reply_off, "{what}, {allowed:?}: {p}");
                assert_eq!(state(&on), state(&off), "{what}, {allowed:?}: {p}");
                let stopped = reply.as_ref().is_ok_and(|r| r.contains("\"stopped_by_contact\":{"));
                ended.insert((stopped, reply.is_err() || used.iter().any(|(checked, ..)| allowed == Some(*checked))));
            }
        }
        // Drives stopped by a contact are among them, and drives that used up what they were allowed.
        assert!(ended.iter().any(|(stopped, _)| *stopped) && ended.iter().any(|(_, all)| *all), "{what}: {ended:?}");
    }
}

/// An arm 100 long and 4 wide turning about z at the origin, "Joint", from along x: past the ends of a dozen
/// posts, half a millimetre or more clear of its tip, into one 60 degrees round, halfway out. Turned, its box
/// meets those of the posts.
fn an_arm_among_posts() -> Session {
    let mut s = Session::default();
    let mut set = vec!["Arm".to_string()];
    let past = (0..12).map(|k| (103.5, 20.0 + 5.0 * f64::from(k)));
    for (k, (out, turn)) in past.chain([(50.0, 60.0)]).enumerate() {
        let (name, turn) = (format!("Post{k}"), turn.to_radians());
        let (x, y) = (out * turn.det_cos(), out * turn.det_sin());
        part(&mut s, &name, &[block([x - 2.0, y - 2.0, 0.0], [x + 2.0, y + 2.0, 10.0], "new")]);
        let id = occurrence(&s, &name);
        run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
        set.push(name);
    }
    part(&mut s, "Arm", &[block([0.0, -2.0, 0.0], [100.0, 2.0, 10.0], "new")]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Arm", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": set}));
    s
}

/// A ball of radius 5 on a slider along x, "Joint", 5 before a wall: a pair decided on its faces.
fn a_ball_before_a_wall() -> Session {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 20, "corner": [0, -25, -10]}))]);
    part(&mut s, "Ball", &[("solid.sphere", json!({"radius": 5, "center": [20, 0, 0], "operation": "new"}))]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Ball");
    assert_eq!(flat_pairs(&s), 0);
    s
}

/// With `switch` on and off, a runner driven to a gate and back after each way the design can change between
/// two drives: a parameter, a feature, a body more, the set's members, the set off and on, a part suppressed
/// and back, the joint's limits, a part moved by hand, a part named otherwise, undo and redo, the design
/// opened again, and another design in its place. Each time the positions placed, what the drives used of their
/// budgets, the replies and the designs are the same to the last bit, and the runner stops where the changed
/// design has it stop.
fn same_drives_through_changes_with(switch: impl Fn(bool)) {
    use super::counts;
    let posts = 12;
    let saved = std::cell::RefCell::new(String::new());
    let make = || {
        let mut s = Session::default();
        a_runner_to_a_gate(&mut s, posts, 160.0);
        s
    };
    type Change<'a> = Box<dyn Fn(&mut Session) + 'a>;
    fn does(command: &'static str, p: Value) -> Change<'static> {
        Box::new(move |s| drop(run(s, command, p.clone())))
    }
    let all: Vec<String> = (0..posts).map(|i| format!("Post{i}")).chain(["Gate".into(), "Runner".into()]).collect();
    let without: Vec<&String> = all.iter().filter(|name| *name != "Gate").collect();
    let moved_by_hand = |s: &mut Session| {
        let post = occurrence(s, "Post4");
        run(s, "occurrence.ground", json!({"occurrence": post, "grounded": false}));
        run(s, "occurrence.move", json!({"occurrence": post, "translate": [0, -6, 0]}));
        run(s, "occurrence.ground", json!({"occurrence": post, "grounded": true}));
    };
    let body_more = |s: &mut Session| {
        run(s, "component.activate", json!({"component": "Post6"}));
        run(
            s,
            "solid.box",
            json!({"length": 4, "width": 20, "height": 4, "corner": [87, 0, 0], "operation": "new", "body_name": "Bar", "name": "Bar"}),
        );
        run(s, "component.activate", json!({"component": 0}));
    };
    let far = 400.0;
    // Where the runner stops after each change.
    let changes: Vec<(&str, Change, f64)> = vec![
        ("nothing", Box::new(|_| {}), 150.0),
        ("saved", Box::new(|s| *saved.borrow_mut() = s.doc.to_json()), 150.0),
        ("a parameter", does("parameters.change", json!({"name": "gate", "expression": "140 mm"})), 130.0),
        ("a feature", does("timeline.edit", json!({"feature": "Gate box", "set": {"width": 12}})), 130.0),
        ("a body more", Box::new(body_more), 77.0),
        ("a body less", does("timeline.suppress", json!({"feature": "Bar", "suppressed": true})), 130.0),
        ("the body back", does("timeline.suppress", json!({"feature": "Bar", "suppressed": false})), 77.0),
        ("the body gone", does("timeline.delete", json!({"feature": "Bar"})), 130.0),
        ("a member less", does("contact.edit", json!({"set": "Way", "occurrences": without})), far),
        ("the member back", does("contact.edit", json!({"set": "Way", "occurrences": all})), 130.0),
        ("the set off", does("contact.edit", json!({"set": "Way", "suppressed": true})), far),
        ("the set on", does("contact.edit", json!({"set": "Way", "suppressed": false})), 130.0),
        ("sets off", does("contact.enable_sets", json!({"enabled": false})), far),
        ("sets on", does("contact.enable_sets", json!({"enabled": true})), 130.0),
        ("a limit", does("joint.limits", json!({"joint": "Joint", "min": 0, "max": 60})), 60.0),
        ("a limit further on", does("joint.limits", json!({"joint": "Joint", "min": 0, "max": 500})), 130.0),
        ("a part moved by hand", Box::new(moved_by_hand), 53.0),
        (
            "a part named otherwise",
            Box::new(|s| {
                let id = occurrence(s, "Post4");
                s.doc_mut().occurrences.iter_mut().find(|o| o.id == id).unwrap().name = "Stub".into();
            }),
            53.0,
        ),
    ];
    let state = |s: &Session| {
        let placed: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform.map(|row| row.map(f64::to_bits)))).collect();
        (s.doc.to_json(), placed, rail(s, "Joint").to_bits(), s.revision, s.undo.len())
    };
    fn rail(s: &Session, joint: &str) -> f64 {
        s.doc.assembly.joints.iter().find(|j| j.name == joint).unwrap().values[0]
    }
    let (mut on, mut off) = (make(), make());
    // Both from the same start, driven on from where each ended and back: where the first drive ends.
    let mut drives = |what: &str, change: &dyn Fn(&mut Session)| {
        let mut ends = Vec::new();
        let mut go = |s: &mut Session, with: bool| {
            switch(with);
            change(s);
            counts::take_spent();
            let mut out = Vec::new();
            for to in [20.0, far, far, 30.0, 0.0] {
                out.push(counts::way_of(|| {
                    s.execute("joint.drive", &json!({"joint": "Joint", "value": to})).map(|r| r.to_string()).map_err(|e| e.to_string())
                }));
                if to == far {
                    ends.push(rail(s, "Joint"));
                }
            }
            let (used, stands) = (counts::take_spent(), state(s));
            switch(true);
            (out, used, stands)
        };
        assert_eq!(go(&mut on, true), go(&mut off, false), "{what}");
        ends[0]
    };
    for (what, change, stop) in &changes {
        let end = drives(what, change);
        assert!((end - stop).abs() < 1e-3, "{what}: {end}");
    }
    // Back through the drives and the changes among them, and on again.
    for (what, command, times) in [("undone", "edit.undo", 30), ("undone further", "edit.undo", 25), ("undone, then done again", "edit.undo", 9)] {
        let end = drives(what, &|s| {
            for _ in 0..times {
                run(s, command, json!({}));
            }
            if what.ends_with("again") {
                (0..6).for_each(|_| drop(run(s, "edit.redo", json!({}))));
            }
        });
        assert!(end > 50.0, "{what}: {end}");
    }
    let end = drives("opened again", &|s| *s.doc_mut() = solidcraft_doc::Document::from_json(&saved.borrow()).unwrap());
    assert!((end - 150.0).abs() < 1e-3, "{end}");
    let end = drives("another design", &|s| {
        run(s, "file.new", json!({"name": "Next"}));
        a_runner_to_a_gate(s, posts, 100.0);
    });
    assert!((end - 90.0).abs() < 1e-3, "{end}");
}

/// Along how many directions the bodies the session keeps have been read.
fn directions_read(s: &Session) -> usize {
    let kept = s.contact_meshes.lock().unwrap();
    kept.0.values().filter_map(|m| m.outlines.get()).map(solidcraft_feature_contact::Directions::read).sum()
}

/// A round pin in a hole of a plate with three more through it, on a slider along x.
fn a_pin_in_a_drilled_plate() -> Session {
    let mut s = Session::default();
    let hole = |x: f64, y: f64| ("solid.cylinder", json!({"radius": 4, "height": 10, "base": [x, y, -1], "operation": "cut"}));
    let plate = block([-20.0, -20.0, 0.0], [40.0, 20.0, 8.0], "new");
    part(&mut s, "Plate", &[plate, hole(0.0, 0.0), hole(12.0, 5.0), hole(24.0, -6.0), hole(33.0, 9.0)]);
    part(&mut s, "Pin", &[("solid.cylinder", json!({"radius": 2, "height": 20, "base": [0, 0, -5], "operation": "new"}))]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Plate", "Pin");
    s
}

/// A toothed wheel about z, and a block in one of its gaps, turning about the same axis.
fn a_block_between_teeth() -> Session {
    let mut s = Session::default();
    let hub = ("solid.cylinder", json!({"radius": 10, "height": 6, "base": [0, 0, 0], "operation": "new"}));
    part(&mut s, "Wheel", &[hub, block([-16.0, -1.5, 0.0], [16.0, 1.5, 6.0], "join"), block([-1.5, -16.0, 0.0], [1.5, 16.0, 6.0], "join")]);
    part(&mut s, "Tooth", &[block([9.0, 9.0, 1.0], [12.0, 12.0, 5.0], "new")]);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Wheel", "Tooth");
    s
}

/// Two combs of `teeth` teeth each, those of one in the gaps of the other, which slides across them: both
/// are flat along x, y and z.
fn two_combs(teeth: usize) -> Session {
    let mut s = Session::default();
    let comb = |y: [f64; 2], tooth: [f64; 2], from: f64| -> Vec<(&'static str, Value)> {
        let long = 10.0 * teeth as f64;
        let mut made = vec![block([0.0, y[0], 0.0], [long + 5.0, y[1], 6.0], "new")];
        made.extend((0..teeth).map(|k| from + 10.0 * k as f64).map(|x| block([x, tooth[0], 0.0], [x + 3.0, tooth[1], 6.0], "join")));
        made
    };
    part(&mut s, "Lower", &comb([0.0, 5.0], [5.0, 20.0], 0.0));
    part(&mut s, "Upper", &comb([22.0, 27.0], [8.0, 22.0], 5.0));
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Lower", "Upper");
    s
}

/// A block drilled along y on a slider along x before a stepped one: both are flat along x, y and z, the
/// first with a hole across along two of them, the second of two layers along two.
fn a_drilled_block_before_a_stepped_one() -> Session {
    let mut s = Session::default();
    part(&mut s, "Stepped", &[block([20.0, 0.0, 0.0], [40.0, 10.0, 10.0], "new"), block([30.0, 0.0, 10.0], [40.0, 10.0, 20.0], "join")]);
    let across = json!({"plane": "XZ", "offset": 0, "name": "Hole"});
    let hole = [("sketch.create", across), ("sketch.circle.center", json!({"center": [6, 10], "radius": 3})), ("sketch.finish", json!({}))];
    let through = ("solid.extrude", json!({"distance": 40, "direction": "symmetric", "operation": "cut", "body_name": "Drilled"}));
    let mut made = vec![block([0.0, 0.0, 2.0], [12.0, 10.0, 18.0], "new")];
    made.extend(hole);
    made.push(through);
    part(&mut s, "Drilled", &made);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Stepped", "Drilled");
    s
}

/// A plate with a round boss out of its side along y, which leaves it no outline along x or z, and a block
/// on a slider along x that is flat along x, y and z.
fn a_block_before_a_plate_with_a_boss() -> Session {
    let mut s = Session::default();
    let across = json!({"plane": "XZ", "offset": 0, "name": "Boss"});
    let boss = [("sketch.create", across), ("sketch.circle.center", json!({"center": [30, 5], "radius": 3})), ("sketch.finish", json!({}))];
    let out = ("solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "join"}));
    let mut made = vec![block([20.0, 0.0, 0.0], [40.0, 10.0, 10.0], "new")];
    made.extend(boss);
    made.push(out);
    part(&mut s, "Bossed", &made);
    part(&mut s, "Block", &[block([0.0, 2.0, 1.0], [10.0, 8.0, 9.0], "new")]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Bossed", "Block");
    s
}

/// A channel along x, open at the top, with a hole down through its floor, on a slider along x ("Slide"),
/// and a bar in it that turns about its own length ("Joint"). Upright they are compared along z, where
/// the channel is the same all through each layer; turned, along x, where the hole passes across it.
fn a_bar_in_a_channel() -> Session {
    let mut s = Session::default();
    let hole = ("solid.cylinder", json!({"radius": 2, "height": 10, "base": [30, 0, -12], "operation": "cut"}));
    let sides = [block([0.0, -12.0, -6.0], [60.0, -8.0, 10.0], "join"), block([0.0, 8.0, -6.0], [60.0, 12.0, 10.0], "join")];
    let mut channel = vec![block([0.0, -12.0, -10.0], [60.0, 12.0, -6.0], "new")];
    channel.extend(sides);
    channel.push(hole);
    part(&mut s, "Channel", &channel);
    part(&mut s, "Bar", &[block([10.0, -7.0, -2.0], [50.0, 7.0, 2.0], "new")]);
    let along = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Channel", "at": along, "name": "Slide"}));
    jointed(&mut s, "revolute", [1.0, 0.0, 0.0], "Channel", "Bar");
    s
}

/// Outlines read along a direction when a pair first needs it, or along every direction of a body with the
/// first: the positions the drives place, what they use of their budgets, their
/// replies and refusals, and the designs they leave are the same to the bit, each drive allowed a few
/// positions or as many as it needs. For each design, along how many directions its bodies are read after its
/// drives, and along how many when every one is: a plate with holes, a wheel with teeth, combs, parts flat
/// along three directions of which the first both share is not the best, a plate with no outline along two of
/// its directions, a bar that turns out of the direction it was compared along first, posts beside a slider's
/// way, a chain, a linkage.
#[test]
fn outlines_read_along_a_direction_when_a_pair_needs_it_leave_drives_as_they_were() {
    use super::counts;
    let to = |joint: &str, value: Value| ("joint.drive", json!({"joint": joint, "value": value}));
    let joint = |values: &[&str]| values.iter().map(|v| to("Joint", json!(v))).collect::<Vec<_>>();
    let wall = 20.0 * 70_f64.to_radians().det_cos() * 6.0 + 6.0;
    let mut chained = [[-2.0, 0.0], [6.0, 0.0], [12.0, 2.0], [13.0, 1.0], [-8.0, 0.0]].map(|by| end_of_chain(6, by)).to_vec();
    chained.extend(joint(&["4 deg", "-3 deg"]));
    let mut turned = vec![to("Slide", json!(1)), to("Slide", json!(2))];
    turned.extend(joint(&["5 deg", "0 deg", "60 deg", "3 deg"]));
    type Case = (&'static str, Box<dyn Fn() -> Session>, Vec<(&'static str, Value)>);
    let cases: Vec<Case> = vec![
        ("a drilled plate", Box::new(a_pin_in_a_drilled_plate), joint(&["1 mm", "9 mm", "-1 mm", "-9 mm"])),
        ("teeth", Box::new(a_block_between_teeth), joint(&["10 deg", "80 deg", "0 deg", "-80 deg"])),
        ("combs", Box::new(|| two_combs(5)), joint(&["1 mm", "9 mm", "-1 mm", "-9 mm"])),
        ("blocks", Box::new(a_drilled_block_before_a_stepped_one), joint(&["3 mm", "30 mm", "1 mm"])),
        ("a bossed plate", Box::new(a_block_before_a_plate_with_a_boss), joint(&["3 mm", "30 mm", "1 mm"])),
        ("a bar that turns", Box::new(a_bar_in_a_channel), turned),
        ("posts", Box::new(|| a_slider_past_posts_and_copies(5, true)), joint(&["12 mm", "40 mm", "200 mm", "3 mm"])),
        ("a chain", Box::new(move || a_chain(6, wall)), chained),
        ("a linkage", Box::new(|| parallelogram_toward_a_wall(60.0)), joint(&["40 deg", "0 deg", "-30 deg", "40 deg"])),
    ];
    let state = |s: &Session| {
        let values: Vec<_> = s.doc.assembly.joints.iter().map(|j| (j.id, j.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect();
        let placed: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform.map(|row| row.map(f64::to_bits)))).collect();
        (s.doc.to_json(), values, placed, s.revision, s.undo.len())
    };
    let mut read = Vec::new();
    for (what, make, drives) in cases {
        for allowed in [Some(2), None] {
            let go = |every: bool| {
                counts::read_every_direction(every);
                let mut s = make();
                let mut stopped = false;
                let mut out = Vec::new();
                for (command, p) in &drives {
                    counts::checks(allowed);
                    counts::take_spent();
                    let went = counts::way_of(|| s.execute(command, p).map(|r| r.to_string()).map_err(|e| e.to_string()));
                    counts::checks(None);
                    stopped |= went.1.as_ref().is_ok_and(|r| r.contains("\"stopped_by_contact\":{"));
                    out.push((went, counts::take_spent(), state(&s)));
                }
                counts::read_every_direction(false);
                (out, stopped, directions_read(&s))
            };
            let ((when_needed, stopped, few), (every, _, all)) = (go(false), go(true));
            assert!(stopped || allowed.is_some(), "{what}");
            for ((a, b), (_, p)) in when_needed.iter().zip(&every).zip(&drives) {
                assert_eq!(a, b, "{what}, {allowed:?}: {p}");
            }
            if allowed.is_none() {
                read.push((what, few, all));
            }
        }
    }
    // Of each design, along how many directions its bodies were read, and along how many with every one read.
    let want = [
        ("a drilled plate", 2, 4),
        ("teeth", 2, 6),
        ("combs", 2, 6),
        ("blocks", 2, 6),
        ("a bossed plate", 4, 6),
        ("a bar that turns", 4, 6),
        ("posts", 2, 6),
        ("a chain", 7, 15),
        ("a linkage", 2, 6),
    ];
    assert_eq!(read, want);
}

/// Drives with outlines read along a direction when a pair first needs it go as ones with every direction of a
/// body read with the first.
#[test]
fn drives_that_read_a_direction_when_a_pair_needs_it_are_as_without() {
    let switch = |on: bool| super::counts::read_every_direction(!on);
    same_drives_on_and_off(switch);
    same_drives_within_budgets_on_and_off(switch);
    same_drives_through_changes_with(switch);
    switch(true);
}

/// A direction no pair needs at first is read at the step that first needs it, and once: a bar in a
/// channel is compared along z while the channel slides, along x once the bar turns, and then nothing more
/// is read, whichever way it turns.
#[test]
fn a_direction_first_needed_by_a_later_step_is_read_at_that_step() {
    let steps =
        [("Slide", "1 mm"), ("Slide", "2 mm"), ("Joint", "5 deg"), ("Joint", "9 deg"), ("Joint", "0 deg"), ("Slide", "0 mm"), ("Joint", "60 deg")];
    let read = |every: bool| {
        super::counts::read_every_direction(every);
        let mut s = a_bar_in_a_channel();
        let read = steps.map(|(joint, to)| {
            run(&mut s, "joint.drive", json!({"joint": joint, "value": to}));
            directions_read(&s)
        });
        super::counts::read_every_direction(false);
        read
    };
    assert_eq!(read(false), [2, 2, 4, 4, 4, 4, 4]);
    assert_eq!(read(true), [6; 7]);
}

/// Drives of a design that shares its reserved body names with the ones it was copied from go as those of a design
/// that has its own, copied and compared one by one.
#[test]
fn drives_of_designs_that_share_their_reserved_names_are_as_without() {
    same_drives_through_changes(|s| {
        let apart = s.doc.reserved_body_names.iter().cloned().collect();
        s.doc_mut().reserved_body_names = apart;
    });
}

/// The steps of a drag hold one set of reserved body names between them, the design's as before the first, and so
/// does what is undone. One name more makes a set of its own.
#[test]
fn the_steps_of_a_drag_share_the_reserved_names_of_the_design() {
    let mut s = a_slider_past_a_row_of_posts(4);
    s.doc_mut().reserved_body_names.extend((100..130).map(|k| format!("Body{k}")));
    let names = |d: &solidcraft_doc::Document| d.reserved_body_names.iter().map(|n| n.as_ptr()).collect::<Vec<_>>();
    let first = s.doc.clone();
    let from = s.undo.len();
    for value in [12, 30, 5, 41] {
        drive(&mut s, json!(value));
        assert_eq!(names(&s.doc), names(&first), "{value}");
    }
    assert!(s.undo.len() > from);
    assert!(s.undo[from..].iter().all(|step| names(&step.doc) == names(&first)));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s.doc), names(&first));
    s.doc_mut().reserved_body_names.insert("Body130".into());
    assert_eq!((s.doc.reserved_body_names.len(), first.reserved_body_names.len()), (first.reserved_body_names.len() + 1, names(&first).len()));
}
