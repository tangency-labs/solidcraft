use super::*;
use solidcraft_derive::json;

/// The radius of the round at the foot of the wall.
const R: f64 = 2.0;
/// The radius of the pins and holes.
const PIN: f64 = 0.4;
/// How far their middles stand from the wall before it moves: clear of the round.
const OFF: f64 = 2.45;

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall and 10 thick along its back,
/// `feature` made on the block's top in front of it (its middle at `x + 10`, [`OFF`] from the
/// wall), and the wall's foot (y -10, z 12) rounded [`R`].
fn walled(s: &mut Session, x: f64, name: &str, feature: Feature) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 20, "width": 30, "height": 12, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 12], "length": 20, "width": 10, "height": 9, "operation": "join"}));
    let (from, height, operation) = match feature {
        Feature::Pin(h) => (10.0, h + 2.0, "join"),
        Feature::Hole(h) => (12.0 - h, h + 1.0, "cut"),
        Feature::Through => (-1.0, 14.0, "cut"),
    };
    run(
        s,
        "solid.cylinder",
        json!({"radius": PIN, "height": height, "base": [x + 10.0, -10.0 - OFF, from], "axis": [0, 0, 1], "operation": operation}),
    );
    run(s, "solid.fillet", json!({"edges": [[x + 1.0, -10, 12]], "radius": R}));
}

/// What stands on, or is cut in, the block's top.
#[derive(Clone, Copy, Debug)]
enum Feature {
    /// A pin this tall.
    Pin(f64),
    /// A blind hole this deep.
    Hole(f64),
    /// A hole right through the block.
    Through,
}

/// The part of the round over the circle of radius [`PIN`] whose middle is `off` from the wall,
/// up to `cap` above the block's top: the round is `R - sqrt(R^2 - (R - t)^2)` high at `t` from
/// the wall (0 past `R`), over the circle's chord there, summed over its half angle.
fn under_round(off: f64, cap: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - PIN * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * PIN * PIN * a.det_sin() * a.det_sin() * height.min(cap) * step
        })
        .sum()
}

/// The block and its wall moved out by `d`, its foot rounded, and nothing on it: the wall's
/// `20 (10 + d) 9` and the round's spandrel.
fn bare(d: f64) -> f64 {
    7200.0 + 180.0 * (10.0 + d) + (1.0 - PI / 4.0) * R * R * 20.0
}

/// [`bare`] with `feature`: a pin adds what of it stands clear of the round, a hole takes its own
/// depth and its way up through the round.
fn with(feature: Feature, d: f64) -> f64 {
    let circle = PI * PIN * PIN;
    let off = OFF - d;
    bare(d)
        + match feature {
            Feature::Pin(h) => circle * h - under_round(off, h),
            Feature::Hole(h) => -circle * h - under_round(off, f64::MAX),
            Feature::Through => -circle * 12.0 - under_round(off, f64::MAX),
        }
}

/// A wall moved out until its round rolls over a pin or a hole keeps it: a tall pin and a hole
/// go right through the round, and a pin 0.3 high stands clear of it only on its far side (at 1.4:
/// where the round is lower than 0.3, from 0.946 of the wall on). Up to 0.69.0 the pins and the
/// blind holes went without a word from 1.0 on, and the through hole was refused.
#[test]
fn a_round_that_follows_a_wall_over_a_pin_or_a_hole_keeps_it() {
    for feature in [Feature::Pin(6.0), Feature::Pin(0.3), Feature::Hole(4.0), Feature::Through] {
        for d in [0.6, 1.0, 1.4, 1.8] {
            let mut s = Session::default();
            walled(&mut s, 0.0, "B", feature);
            run(&mut s, "solid.offset_face", json!({"faces": [[1, -10, 18]], "distance": d}));
            let (got, want) = (volume(&mut s), with(feature, d));
            assert!((got - want).abs() < 1e-4, "{feature:?} at {d}: {got} against {want}");
        }
    }
}

/// A pin the round covers whole (0.3 high, all of it under the round once the wall has moved 2)
/// is inside the round: nothing of it is lost, and it does not stop the move.
#[test]
fn a_low_pin_the_round_covers_whole_is_inside_it() {
    let mut s = Session::default();
    walled(&mut s, 0.0, "B", Feature::Pin(0.3));
    run(&mut s, "solid.offset_face", json!({"faces": [[1, -10, 18]], "distance": 2.0}));
    let got = volume(&mut s);
    assert!((got - bare(2.0)).abs() < 1e-5, "{got}");
}

/// A pin that ends up touching the round's edge exactly (its far side 2 from the wall) isn't
/// built yet: refused, naming it, and the part stays as it was.
#[test]
fn a_move_that_would_lose_a_pin_is_refused_and_names_it() {
    let mut s = Session::default();
    walled(&mut s, 0.0, "B", Feature::Pin(6.0));
    let before = volume(&mut s);
    let d = OFF + PIN - R;
    let e = s.execute("solid.offset_face", &json!({"faces": [[1, -10, 18]], "distance": d})).unwrap_err().to_string();
    assert!(e.contains("would remove the boss at (10.000, -12.450, 12.000)"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
}

/// `offset-lost-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// "Pinned" and "Drilled" of [`walled`] with a pin 6 tall and a hole 4 deep, each wall moved out
/// by 1, saved with no error as [`bare`], the pin gone and the hole filled. Opened, both are
/// shown as saved; the rebuild says both came out differently and keeps the saved ones. Undo
/// shows the rebuild, with the pin and the hole.
#[test]
fn offsets_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-lost-pin-and-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    for name in ["Pinned", "Drilled"] {
        let got = volume_of(&mut s, name);
        assert!((got - bare(1.0)).abs() < 1e-5, "{name} as saved: {got}");
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("Drilled") && said.contains("came out differently"), "{said}");
    for name in ["Pinned", "Drilled"] {
        let got = volume_of(&mut s, name);
        assert!((got - bare(1.0)).abs() < 1e-5, "{name} kept: {got}");
    }
    run(&mut s, "edit.undo", json!({}));
    for (name, feature) in [("Pinned", Feature::Pin(6.0)), ("Drilled", Feature::Hole(4.0))] {
        let got = volume_of(&mut s, name);
        assert!((got - with(feature, 1.0)).abs() < 1e-4, "{name} rebuilt: {got}");
    }
}

/// The hole's direction from the round's axis in [`drilled_corner`], along x and y.
const BORE: [f64; 2] = [0.842_205_698, 0.539_156_342];

/// A block 44.76 x `width` x 19.122 with its corner at x 44.76 rounded 3.722 by joining a whole
/// cylinder, and a hole of radius 0.998 drilled along [`BORE`] through (41.038, 37.4), the round's
/// axis while the block is 41.122 wide (#38221).
fn drilled_corner(s: &mut Session, width: f64) {
    let y = width - 3.722;
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 44.76, "width": width, "height": 19.122, "body_name": "Corner"}));
    run(s, "solid.box", json!({"corner": [41.038, y, -1], "length": 4.722, "width": 4.722, "height": 21.122, "operation": "cut"}));
    run(s, "solid.cylinder", json!({"base": [41.038, y, 0], "axis": [0, 0, 1], "radius": 3.722, "height": 19.122, "operation": "join"}));
    let base = [41.038 - 296.294 * BORE[0], 37.4 - 296.294 * BORE[1], 11.866];
    run(s, "solid.cylinder", json!({"base": base, "axis": [BORE[0], BORE[1], 0], "radius": 0.998, "height": 600, "operation": "cut"}));
}

/// The volume of [`drilled_corner`]: 19.122 of the block's section, less the square corner outside
/// the round, less the hole. The hole's chord at `t` across its axis is `2 sqrt(q^2 - t^2)` high.
/// It starts on the plane x 0, on average where the axis meets it, and ends on the round, `h`
/// across from the hole's axis and `u` along it from (41.038, 37.4), at `u + sqrt(R^2 - (t - h)^2)`.
/// With `t = q sin a` the sum over the hole's width has no root at its ends.
fn drilled_corner_volume(width: f64) -> f64 {
    let (r, q, high) = (3.722, 0.998, 19.122);
    let [c, s] = BORE;
    let up = width - 3.722 - 37.4;
    let (u, h) = (up * s, up * c);
    let n = 2_000;
    let step = PI / f64::from(n);
    let ends: f64 = (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step - PI / 2.0;
            let off = q * a.det_sin() - h;
            2.0 * q * q * a.det_cos() * a.det_cos() * (r * r - off * off).sqrt() * step
        })
        .sum();
    high * (44.76 * width - (1.0 - PI / 4.0) * r * r) - PI * q * q * (41.038 / c + u) - ends
}

/// The round follows the side moved, in and out, though the seam of its cylinder splits it into two
/// faces and the hole cuts that seam in two. Up to 0.70.0 it stayed behind: 34697.811 for 34680.825
/// at -0.345, and 35367.856 for 35402.676 at 0.5. The hole itself stays where it was drilled.
#[test]
fn a_joined_round_with_a_hole_across_its_seam_follows_its_side() {
    for d in [-0.345, 0.5] {
        let mut s = Session::default();
        drilled_corner(&mut s, 41.122);
        let (got, want) = (volume(&mut s), drilled_corner_volume(41.122));
        assert!((got - want).abs() < 1e-3, "as drawn: {got} against {want}");
        run(&mut s, "solid.offset_face", json!({"faces": [[4, 41.122, 17.783_46]], "distance": d}));
        let (got, want) = (volume(&mut s), drilled_corner_volume(41.122 + d));
        assert!((got - want).abs() < 1e-3, "moved {d}: {got} against {want}");
    }
}

/// `offset-round-split-by-hole-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// [`drilled_corner`] 41.122 wide with its side moved in by 0.345, saved with no error and the
/// round left behind (34697.81141157096). Opened, it is shown as saved; the rebuild says it came
/// out differently and keeps the saved one, and Undo shows the rebuild, the round along.
#[test]
fn a_round_0_69_0_left_behind_says_so_when_opened() {
    let saved = 34697.81141157096;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-round-split-by-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume_of(&mut s, "Corner");
    assert!((got - saved).abs() < 1e-5, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Corner") && said.contains("came out differently"), "{said}");
    let got = volume_of(&mut s, "Corner");
    assert!((got - saved).abs() < 1e-5, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let (got, want) = (volume_of(&mut s, "Corner"), drilled_corner_volume(40.777));
    assert!((got - want).abs() < 1e-3, "rebuilt: {got} against {want}");
}

/// The same pins and holes beside the bend of a sheet 3 thick and 20 wide: its upright leg's inner
/// face moves in, and the bend's inner round [`R`] rolls over them. The leg gains `17 x 20 d`,
/// the round over the pin or in the hole as in [`with`], and the outer round of 5 stays.
#[test]
fn a_bend_that_follows_its_leg_over_a_pin_or_a_hole_keeps_it() {
    let circle = PI * PIN * PIN;
    let sheet = 20.0 * (15.0 * 3.0 + 25.0 * 3.0 + PI * (25.0 - R * R) / 4.0);
    for feature in [Feature::Pin(6.0), Feature::Pin(0.3), Feature::Hole(2.0), Feature::Through] {
        for d in [-0.6, 0.6, 1.0, 1.4, 1.8] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            let at = |r: f64| 5.0 - r * 0.5_f64.sqrt();
            // The plane's second axis points down.
            run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, -20], [3, -20], [3, -5]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [3, -5], "through": [at(R), -at(R)], "end": [5, -3]}));
            run(&mut s, "sketch.line", json!({"points": [[5, -3], [30, -3], [30, 0], [5, 0]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [5, 0], "through": [at(5.0), -at(5.0)], "end": [0, -5]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "B"}));
            let (from, height, operation, adds) = match feature {
                Feature::Pin(h) => (2.0, h + 1.0, "join", circle * h - under_round(OFF - d, h)),
                Feature::Hole(h) => (3.0 - h, h + 1.0, "cut", -circle * h - under_round(OFF - d, f64::MAX)),
                Feature::Through => (-1.0, 5.0, "cut", -circle * 3.0 - under_round(OFF - d, f64::MAX)),
            };
            let cylinder = json!({"radius": PIN, "height": height, "base": [3.0 + OFF, 10, from], "axis": [0, 0, 1], "operation": operation});
            run(&mut s, "solid.cylinder", cylinder);
            run(&mut s, "solid.offset_face", json!({"faces": [[3, 5, 15]], "distance": d}));
            let (got, want) = (volume(&mut s), sheet + 340.0 * d + adds);
            assert!((got - want).abs() < 1e-4, "{feature:?} at {d}: {got} against {want}");
        }
    }
}
