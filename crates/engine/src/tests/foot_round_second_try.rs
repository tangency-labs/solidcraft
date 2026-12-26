//! A round at a wall's foot, larger than the wall is high in a slot across its top (solidcraft#39163).

use solidcraft_math::det::DetMath;

use solidcraft_derive::json;

use super::*;

/// 0.70.0 built it and 0.71.0 refused it: the first, quick build of the round carried on over the
/// wall's top failed, and the size that fits was then taken as final, without the second build
/// with the proofs, which succeeds.
///
/// A test builds with the proofs from the start, so this one asks for the builds the app makes.
///
/// The wall is `t` thick on a 2 mm plate, its top an arc over the block's width, with a slot down
/// to 9.88 and the end past the slot cut off. The round adds, over a wall `h` high, the area
/// between the wall, the floor and the ball's quarter circle below `h`.
#[test]
fn a_foot_round_higher_than_a_slot_in_its_wall_builds_on_the_second_try() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": 28.096815981872407, "width": 52.985375131039646, "height": 2, "corner": [-2.3238159818724076, -26.492687565519823, -2], "operation": "new", "body_name": "A"}),
        );
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "T", "offset": -2.3238159818724076}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-26.493, 13.457], "end": [26.493, 13.457], "through": [0.0, 11.534]}));
        run(&mut s, "sketch.line", json!({"points": [[26.493, 13.457], [26.492687565519823, -1], [-26.492687565519823, -1], [-26.493, 13.457]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "T", "distance": 2.3238159818724076, "operation": "join", "targets": ["A"]}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-3.3238159818724076, 24.622560465213798, -9], "length": 3.3238159818724076, "width": 9, "height": 60, "operation": "cut", "targets": ["A"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-3.3238159818724076, 23.14, 9.88], "length": 3.8238159818724076, "width": 1.72, "height": 60, "operation": "cut", "targets": ["A"]}),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 0]], "radius": 13.773, "body": "A"}));
        let (r, t, half, long) = (13.773_f64, 2.3238159818724076, 26.492687565519823, 28.096815981872407);
        let (chord, sag) = (26.493_f64, 13.457 - 11.534);
        let arc = (chord * chord + sag * sag) / (2.0 * sag);
        let top = |y: f64| 11.534 + arc - (arc * arc - y * y).sqrt();
        let added = |h: f64| {
            let part = |b: f64| r * r * (b.det_sin() - b / 2.0 - (2.0 * b).det_sin() / 4.0);
            part(std::f64::consts::FRAC_PI_2) - part(((r - h.min(r)) / r).det_asin())
        };
        let (slot, end) = (23.14, 24.622560465213798);
        let steps = 20_000;
        let step = (slot + half) / f64::from(steps);
        let under_arc: f64 = (0..steps).map(|i| top(-half + (f64::from(i) + 0.5) * step)).map(|h| (t * h + added(h)) * step).sum();
        let in_slot = (t * 9.88 + added(9.88)) * (end - slot);
        let plate = 2.0 * (long * 2.0 * half - t * (half - end));
        // the outline's far side leans out from the plate's edge to the arc's end
        let lean = t * (chord - half) * (13.457 + 1.0) / 2.0;
        let want = plate + under_arc + in_slot + lean;
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
        assert_eq!(s.model.state().bodies.len(), 1);
    });
}
