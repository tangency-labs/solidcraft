//! Designs with a variable round on a cylinder's closed top rim, 1.405 at its start and 1.605 half
//! way round, that 0.70.0 and 0.73.0 made as one face. Split in two at its peak the face a later
//! step was picked on is gone, so a round that builds as one face stays one.

use super::*;
use cad_geom::det::DetMath;

/// The rim's radius, and how much higher the designs are made than they were saved. The round only
/// moves up, so what that adds is the straight walls' section times this.
const RADIUS: f64 = 36.15;
const HIGHER: f64 = 16.0 - 15.37;
/// The measured volumes of the part at the two heights differ from that by 0.00095 mm3, 1.5e-8 of
/// the part's 63,000: twice that is allowed.
const MEASURED: f64 = 0.002;

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{file}: rebuilt as it was saved, so nothing is said: {said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    s
}

/// The volume of `body` with its number of faces.
fn part(s: &mut Session, body: &str) -> (f64, usize) {
    let state = s.world_state().unwrap();
    let body = &state.body(body).unwrap().body;
    (solidcraft_kernel::measure_mass(body).unwrap().volume, body.face_count())
}

/// The area of the face of Part with this name.
fn face_area(s: &mut Session, name: &str) -> f64 {
    let reply = run(s, "model.faces", json!({"body": "Part"}));
    let faces = reply["faces"].as_array().unwrap();
    faces.iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name}: {reply}"))["area"].as_f64().unwrap()
}

/// `test` as tests run, always certified, and as the app runs it: with the design's own "Certify
/// geometry", off unless it is switched on.
fn both_ways(test: impl Fn()) {
    test();
    solidcraft_kernel::rigor::following_designs(test);
}

/// An Offset copy at distance 0 picked on the round, a quarter of the way round. It was lost, with
/// a message to pick the face again, and the part no longer followed its height.
#[test]
fn a_copy_of_a_variable_round_saved_by_0_70_0_and_0_73_0_is_still_there_and_follows_the_height() {
    both_ways(copies_follow_the_height);
}

fn copies_follow_the_height() {
    for file in ["variable-round-copied-0.70.0.sc", "variable-round-copied-0.73.0.sc"] {
        let mut s = opened(file);
        let (saved, faces) = part(&mut s, "Part");
        assert!((saved - 62992.081923).abs() < 1e-5, "{file}: as saved, {saved}");
        assert_eq!(faces, 4, "{file}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "16"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let (higher, faces) = part(&mut s, "Part");
        let added = PI * RADIUS * RADIUS * HIGHER;
        assert!((higher - saved - added).abs() < MEASURED, "{file}: {higher} from {saved}, {added} more");
        assert_eq!(faces, 4, "{file}");
        // the copy is the whole round: its area is the face's
        let copy = s.world_state().unwrap().body("Copy").unwrap().body.clone();
        assert_eq!(copy.face_count(), 1, "{file}");
        let copied = copy.face_area(0).unwrap().unwrap();
        let round = face_area(&mut s, "F2:blend(F1:side|F1:top)");
        assert!((copied - round).abs() < 1e-5 * round, "{file}: {copied} of {round}");
    }
}

/// A notch cut through the round, with a chamfer of 0.5 on its edge that also takes a corner off the
/// round and runs on down the wall. 0.73.0 took one offset for all of it, the one for the top, where
/// the faces meet at 90 degrees. The wall and the rim's side meet at 83.6, and there it came out
/// 0.56 (#40078). The design opens as it was saved and says that it came out differently. Undo shows
/// the chamfer at its size, and the part follows its height.
#[test]
fn a_notch_through_a_variable_round_saved_by_0_73_0_follows_the_height() {
    both_ways(notch_follows_the_height);
}

/// What a chamfer of `d` takes off the wall at `x = 4`, by its size. The setbacks run from where the
/// tangents at the chamfer's two feet meet: on the wall, as far from the axis as `m`, with
/// `m^2 = r^2 + d^2`. So one foot is `d` further down the wall, and the other on the rim `atan(d / r)`
/// round from there. The wall loses the triangle of the feet and the sharp corner, at `asin(4 / r)`,
/// and the piece between the rim and its chord.
fn off_the_wall(d: f64) -> f64 {
    let m = RADIUS.det_hypot(d);
    let down = [4.0, (m * m - 16.0).sqrt() - d];
    let (corner, foot) = ((4.0 / RADIUS).det_asin(), (4.0 / m).det_asin() + (d / RADIUS).det_atan());
    let on_rim = |a: f64| [RADIUS * a.det_sin(), RADIUS * a.det_cos()];
    let (c, f) = (on_rim(corner), on_rim(foot));
    let triangle = ((down[0] - c[0]) * (f[1] - c[1]) - (f[0] - c[0]) * (down[1] - c[1])).abs() / 2.0;
    let round = foot - corner;
    triangle + RADIUS * RADIUS / 2.0 * (round - round.det_sin())
}

/// The notch's floor is larger by what the chamfer takes off the wall ([`off_the_wall`]): 0.123454
/// mm2. 0.73.0's was a quarter larger.
fn notch_follows_the_height() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-notched-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    let (kept, _) = part(&mut s, "Part");
    assert!((kept - 62489.436755).abs() < 1e-5, "as saved, {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (saved, faces) = part(&mut s, "Part");
    let floor = face_area(&mut s, "F3:-z");
    let q = (4.0 / RADIUS).det_asin();
    // the floor without the chamfer: the rim's circle over x from -4 to 4, down to y = 30
    let bare = 4.0 * RADIUS * q.det_cos() + RADIUS * RADIUS * q - 240.0;
    let want = off_the_wall(0.5);
    let taken = floor - bare;
    assert!((taken - want).abs() < 1e-5, "the chamfer takes {taken} off the wall, not {want}");
    // the walls stand on the bottom less the notch's floor, the chamfer taken off both
    let section = face_area(&mut s, "F1:bottom") - floor;
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "16"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (higher, faces_higher) = part(&mut s, "Part");
    assert!((higher - saved - section * HIGHER).abs() < MEASURED, "{higher} from {saved}, {} more", section * HIGHER);
    assert_eq!(faces, faces_higher);
}

/// The same on discs of radius 36 rounded round their rim, by rounds whose stored form is proved to
/// 0.002 to 0.004 mm only: a notch's edge that runs over the round is chamfered at its size all along.
/// The main version before took one offset for the whole chain, and the chamfer came out 12 to 14% too
/// wide on the round.
#[test]
fn a_chamfer_over_a_small_variable_round_keeps_its_size() {
    for (r, middle, d) in [(0.72, 0.936, 0.504), (1.8, 1.854, 1.08)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 36, "height": 36, "base": [0, 0, 0], "operation": "new", "body_name": "Part"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, 36, 36]], "radius": r, "type": "variable", "radius2": r, "start": [36, 0, 36], "mid": [[0.5, middle]]}),
        );
        run(&mut s, "solid.box", json!({"corner": [-4, 14.4, 18], "length": 8, "width": 36, "height": 36, "operation": "cut", "targets": ["Part"]}));
        let sharp = s.world_state().unwrap().body("Part").unwrap().body.clone();
        run(&mut s, "solid.chamfer", json!({"edges": [[4, 21.6, 36]], "distance": d}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{r}: {:?}", s.model.results);
        let made = s.world_state().unwrap().body("Part").unwrap().body.clone();
        let wide = widest_on_the_wall(&sharp, &made);
        assert!((wide - d).abs() < 1e-3 * d, "{r}: {wide} wide, asked {d}");
    }
}

/// How far the chamfer's edge on the wall at `x = 4` runs from the edges the wall had, at most.
fn widest_on_the_wall(before: &solidcraft_kernel::Body, after: &solidcraft_kernel::Body) -> f64 {
    type Line = Vec<cad_values::Vec3>;
    let on_wall = |b: &solidcraft_kernel::Body| -> Vec<Line> {
        let mut lines = b.edge_polylines(1e-4).unwrap();
        lines.retain(|l: &Line| l.iter().all(|p| (p.x - 4.0).abs() < 1e-7));
        lines
    };
    let old = on_wall(before);
    let from_old = |p: cad_values::Vec3| {
        let spans = old.iter().flat_map(|l| l.windows(2));
        spans
            .map(|w| {
                let along = w[1] - w[0];
                let t = ((p - w[0]).dot(along) / along.dot(along).max(1e-300)).clamp(0.0, 1.0);
                (p - (w[0] + along * t)).length()
            })
            .fold(f64::INFINITY, f64::min)
    };
    on_wall(after).into_iter().flatten().map(from_old).fold(0.0, f64::max)
}

/// Three rims refused before #36858: its wider search for where the round's two halves cross still
/// builds them, now after the way before has refused. The volumes are the exact ones: at each angle
/// the section loses the piece between the corner and the ball's arc, turned about the axis, summed
/// over the angle. The cylinders are within 0.0001 mm3 of theirs and the cone within 0.003.
/// Built as the app does: certified, the way before still makes the cylinders' rounds as one face.
#[test]
fn rims_only_the_wider_crossing_search_builds_are_rounded() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (bottom, top, height, ends, middle, exact, within) in [
            (18.32, 18.32, 30.77, 3.178, 3.197765, 32202.262007, 1e-4),
            (28.62, 28.62, 37.89, 2.524, 2.553727, 97258.224825, 1e-4),
            (33.98, 31.66, 21.59, 1.067, 1.346961, 73042.306445, 3e-3),
        ] {
            let mut s = Session::default();
            if bottom == top {
                run(&mut s, "solid.cylinder", json!({"radius": top, "height": height, "base": [0, 0, 0], "operation": "new", "body_name": "Part"}));
            } else {
                run(&mut s, "solid.cone", json!({"radius": bottom, "top_radius": top, "height": height, "base": [0, 0, 0], "body_name": "Part"}));
            }
            run(
                &mut s,
                "solid.fillet",
                json!({"edges": [[0, top, height]], "radius": ends, "type": "variable", "radius2": ends, "start": [top, 0, height], "mid": [[0.5, middle]]}),
            );
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{top}: {:?}", s.model.results);
            let (volume, faces) = part(&mut s, "Part");
            assert!((volume - exact).abs() < within, "{top}: {volume}");
            assert_eq!(faces, 5, "{top}: split at the peak");
        }
    });
}
