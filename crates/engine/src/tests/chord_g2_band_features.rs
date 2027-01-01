use super::*;
use solidcraft_derive::json;

/// The radius of the constant round the rounds here are as wide as.
const R: f64 = 2.5;

/// What each fillet type is asked for to be as wide as the constant round of [`R`] at a square
/// corner: a chord `R sqrt(2)` wide, or a curvature-continuous (G2) round of the same radius.
fn sizes() -> [(&'static str, f64); 2] {
    [("chord", R * 2f64.sqrt()), ("curvature", R)]
}

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall along its back, whose foot (y
/// -10, z 12) the tests round.
fn block(s: &mut Session, x: f64, name: &str) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 20, "width": 30, "height": 12, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 12], "length": 20, "width": 10, "height": 9, "operation": "join"}));
}

/// A pin of radius 0.5, `height` over the block's top, `off` from the wall.
fn pin(s: &mut Session, off: f64, height: f64) {
    run(
        s,
        "solid.cylinder",
        json!({"radius": 0.5, "height": height + 2.0, "base": [10.0, -10.0 - off, 10.0], "axis": [0, 0, 1], "operation": "join"}),
    );
}

/// A hole of radius 0.5, 4 deep in the block's top, `off` from the wall.
fn hole(s: &mut Session, off: f64) {
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": 5, "base": [10.0, -10.0 - off, 8.0], "axis": [0, 0, 1], "operation": "cut"}));
}

/// What a round 20 long adds: the spandrel between the circle and the corner, whichever type.
fn fill() -> f64 {
    (1.0 - PI / 4.0) * R * R * 20.0
}

/// How much of a circular round's fill stands over the hole of radius 0.5 whose middle is `off`
/// from the wall: the round's height `R - sqrt(R^2 - (R - t)^2)` at `t` from the wall (none past
/// `R`), over the hole's circle, summed over its half angle.
fn over_hole(off: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - 0.5 * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * 0.25 * a.det_sin() * a.det_sin() * height * step
        })
        .sum()
}

/// #36692: a chord or G2 round over a blind hole keeps the hole, running up through the round,
/// as the constant round of the same width does. Both filled it with no message, up to 0.69.1.
/// The chord's round is the circle's, so its volume is a formula. The G2 round's is checked
/// against the same round over a hole right through the block, which it always kept: the round
/// loses the same piece to either hole.
#[test]
fn chord_and_g2_rounds_keep_a_blind_hole_they_roll_over() {
    for off in [0.8, 1.0, 2.0] {
        for (kind, size) in sizes() {
            let added = |through: bool| {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                if through {
                    run(
                        &mut s,
                        "solid.cylinder",
                        json!({"radius": 0.5, "height": 14, "base": [10.0, -10.0 - off, -1.0], "axis": [0, 0, 1], "operation": "cut"}),
                    );
                } else {
                    hole(&mut s, off);
                }
                let before = volume(&mut s);
                run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
                volume(&mut s) - before
            };
            let blind = added(false);
            assert!((blind - added(true)).abs() < 1e-5, "{kind}, {off} from the wall: {blind} against {}", added(true));
            if kind == "chord" {
                let want = fill() - over_hole(off);
                assert!((blind - want).abs() < 1e-5, "{off} from the wall: {blind} against {want}");
            }
        }
    }
}

/// A cylinder up the z axis: where its base is, its radius, its height, and its operation.
type Cylinder = ([f64; 3], f64, f64, &'static str);

/// The parts of #38338: the round's radius, and the counterbores and pins in the floor beside the
/// wall. Each has a pin whose circle touches its counterbore's from inside. The first: the middles
/// are 0.656845 apart, and the radii differ by `1.715 - 1.058155 = 0.656845`.
const TOUCHING_PINS: [(f64, &[Cylinder]); 3] = [
    (4.0, &[([23.045, -14.199, 8.632], 1.715, 30.0, "cut"), ([23.360_943, -13.623_131, 7.632], 1.058_155, 3.787, "join")]),
    (
        3.0,
        &[
            ([22.991, -12.981, 5.463], 1.018, 30.0, "cut"),
            ([22.886_856, -12.694_989, 4.463], 0.713_618, 6.357, "join"),
            ([8.533, -12.753, 7.5], 1.454, 30.0, "cut"),
            ([8.523_315, -12.432_426, 6.5], 0.351_868, 3.607, "join"),
        ],
    ),
    (
        2.5,
        &[
            ([9.414, -13.304, 8.09], 0.821, 30.0, "cut"),
            ([9.802_362, -13.701_627, 7.09], 0.265_183, 3.833, "join"),
            ([15.999, -12.663, 7.192], 1.504, 30.0, "cut"),
            ([15.999, -12.663, 4.849], 1.353_6, 30.0, "cut"),
            ([15.999, -12.663, 0.5], 0.846_752, 11.998, "join"),
        ],
    ),
];

/// #38338: a G2 round over a counterbore whose pin touches its wall from inside. The round is
/// built with the floor carried on over the counterbore, and what it adds over the counterbore is
/// cut off again, along walls that lie on the counterbore's own. 0.70.0 built these parts. Each is
/// the part whose round is made first and the counterbore and pin after it, which asks nothing of
/// the round: the pins stand out of it, so the order changes nothing. In the first part the hole alone
/// leaves 16924.516188, and the pin adds `pi 1.058155^2 (11.419 - 8.632) = 9.803597` to that.
#[test]
fn a_g2_round_over_a_counterbore_whose_pin_touches_its_wall_builds() {
    for (part, (radius, cylinders)) in (1..).zip(TOUCHING_PINS) {
        let built = |round_first: bool| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            let round = |s: &mut Session| run(s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": radius, "type": "curvature"}));
            if round_first {
                round(&mut s);
            }
            for (base, r, height, operation) in cylinders {
                run(&mut s, "solid.cylinder", json!({"base": base, "radius": r, "height": height, "axis": "Z", "operation": operation}));
            }
            if !round_first {
                round(&mut s);
            }
            let m = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(m["body_count"], 1, "part {part}: {m}");
            volume(&mut s)
        };
        let (got, want) = (built(false), built(true));
        assert!((got - want).abs() < 1e-4, "part {part}: {got}, and {want} with the round made first");
        if part == 1 {
            let by_hand = 16_924.516_188 + PI * 1.058_155 * 1.058_155 * 2.787;
            assert!((got - by_hand).abs() < 1e-4, "{got} against {by_hand}");
        }
    }
}

/// #36692: a chord or G2 round keeps a pin taller than the round. A concave round adds material,
/// so its result is the union of the bare rounded block and the pin, in either feature order.
#[test]
fn chord_and_g2_rounds_keep_a_tall_pin() {
    for off in [0.8, 1.0] {
        for (kind, size) in sizes() {
            let built = |round_first: bool| {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                let round = |s: &mut Session| run(s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
                if round_first {
                    round(&mut s);
                    assert!((volume(&mut s) - 9000.0 - fill()).abs() < 1e-5);
                }
                pin(&mut s, off, 6.0);
                if !round_first {
                    round(&mut s);
                }
                volume(&mut s)
            };
            let (got, want) = (built(false), built(true));
            assert!((got - want).abs() < 1e-5, "{kind}, {off} from the wall: {got} against {want}");
            if kind == "chord" {
                let by_hand = 9000.0 + fill() + 6.0 * PI * 0.25 - over_hole(off);
                assert!((got - by_hand).abs() < 1e-5, "{off} from the wall: {got} against {by_hand}");
            }
        }
    }
}

/// #36692: pins and holes the round doesn't reach, or touches at its very end (0.5 and more past
/// the round's 2.5), and a pin
/// lower than the round all over it (0.25 high, 0.8 from the wall, where the round is at least
/// 0.307), which is inside it, build as before.
#[test]
fn chord_and_g2_rounds_beside_pins_and_holes_build_as_before() {
    for (kind, size) in sizes() {
        for off in [3.0, 3.2, 5.0] {
            for is_pin in [true, false] {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                if is_pin {
                    pin(&mut s, off, 6.0);
                } else {
                    hole(&mut s, off);
                }
                let before = volume(&mut s);
                run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
                let added = volume(&mut s) - before;
                assert!((added - fill()).abs() < 1e-5, "{kind}, {off} from the wall, pin {is_pin}: {added}");
            }
        }
        let mut s = Session::default();
        block(&mut s, 0.0, "B");
        pin(&mut s, 0.8, 0.25);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
        let added = volume(&mut s) - before;
        assert!((added - (fill() - PI * 0.25 * 0.25)).abs() < 1e-5, "{kind}, the low pin: {added}");
    }
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
}

/// The error of the feature `name`, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// A counterbore with a pin in it, near a wall whose foot is rounded (#38036). The block is
/// 40 x 30 x 10 with a wall 12 tall along its back; the wall's foot is y -10, z 10.
#[derive(Clone, Copy, Debug)]
struct Counterbore {
    /// The round's radius.
    round: f64,
    /// The counterbore's radius.
    bore: f64,
    /// How deep the counterbore is.
    deep: f64,
    /// How far its middle is from the wall.
    off: f64,
    /// The pin's radius.
    pin: f64,
    /// How far the pin's top is over the block's (below it where negative).
    top: f64,
    /// How much farther from the wall than the counterbore's middle the pin's is.
    aside: f64,
}

impl Counterbore {
    /// The block and the wall.
    fn block(s: &mut Session) {
        run(s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
        run(s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
    }

    /// The counterbore cut and the pin joined, its foot 1 below the counterbore's floor.
    fn cut(self, s: &mut Session) {
        let y = -10.0 - self.off;
        let floor = 10.0 - self.deep;
        run(s, "solid.cylinder", json!({"base": [20, y, floor], "radius": self.bore, "height": 20, "axis": "Z", "operation": "cut"}));
        run(
            s,
            "solid.cylinder",
            json!({"base": [20, y - self.aside, floor - 1.0], "radius": self.pin, "height": 1.0 + self.deep + self.top, "axis": "Z", "operation": "join"}),
        );
    }

    /// The fillet's parameters for a `kind` as wide as the constant round.
    fn fillet(self, kind: &str) -> Value {
        let size = if kind == "chord" { self.round * 2f64.sqrt() } else { self.round };
        json!({"edges": [[3, -10, 10]], "radius": size, "type": kind})
    }

    /// The part's volume with a circular round, the counterbore open and the pin whole: the block
    /// and the wall, 12000 + 4800; the round's fill `(1 - pi/4) r^2 40`, less what of it stands
    /// over the counterbore; less the counterbore's `pi b^2 deep`; and the pin's
    /// `pi p^2 (deep + top)` over its floor. The fill is `r - sqrt(r^2 - (r - t)^2)` high at `t`
    /// from the wall; over the counterbore it is summed over the circle's half angle.
    fn want(self) -> f64 {
        let (r, b) = (self.round, self.bore);
        let n = 20_000;
        let step = PI / f64::from(n);
        let over: f64 = (0..n)
            .map(|i| {
                let a = (f64::from(i) + 0.5) * step;
                let t = self.off - b * a.det_cos();
                let height = if t < r { r - (r * r - (r - t) * (r - t)).sqrt() } else { 0.0 };
                2.0 * b * b * a.det_sin() * a.det_sin() * height * step
            })
            .sum();
        16_800.0 + (1.0 - PI / 4.0) * r * r * 40.0 - over - self.deep * PI * b * b + PI * self.pin * self.pin * (self.deep + self.top)
    }
}

/// The part of #38036. The round of 4 is 0.960 high over the pin's middle, 1.4 from the wall, and
/// `4 - sqrt(16 - 2.2^2)` = 0.659 at its far side, 1.8 from it.
const PINNED: Counterbore = Counterbore { round: 4.0, bore: 1.0, deep: 2.0, off: 1.4, pin: 0.4, top: 0.9, aside: 0.0 };

/// #38036: a round over a counterbore with a pin in it keeps the counterbore open and the pin
/// whole, whether the pin's top is below the block's, level with it, under the round, partly out of
/// it or well over it. One partly out of the round (0.9 on the part of the issue) was refused as
/// losing the counterbore: the round is built with the counterbore closed under it, where the pin
/// is a short boss the round removes a piece of.
#[test]
fn a_round_over_a_counterbore_with_a_pin_in_it_keeps_both() {
    // the volume of the issue: 16800 + 137.345175 - 3.257581 - 6.283185 + 1.457699
    assert!((PINNED.want() - 16_929.262_108).abs() < 1e-5, "{}", PINNED.want());
    let tops = [-0.5, 0.0, 0.5, 0.9, 1.2, 3.0].map(|top| Counterbore { top, ..PINNED });
    let sizes = [
        Counterbore { round: 3.0, bore: 1.0, deep: 2.0, off: 1.4, pin: 0.4, top: 0.5, aside: 0.0 },
        Counterbore { round: 4.0, bore: 1.5, deep: 2.0, off: 1.9, pin: 0.4, top: 0.6, aside: 0.0 },
    ];
    for part in tops.into_iter().chain(sizes) {
        for kind in ["constant", "chord"] {
            let mut s = Session::default();
            Counterbore::block(&mut s);
            part.cut(&mut s);
            run(&mut s, "solid.fillet", part.fillet(kind));
            let got = volume(&mut s);
            assert!((got - part.want()).abs() < 1e-5, "{kind}, {part:?}: {got} against {}", part.want());
        }
    }
}

/// #38036: the same with a curvature-continuous round, whose fill has no such formula: the part is
/// the one whose counterbore and pin are made after the round.
#[test]
fn a_g2_round_over_a_counterbore_with_a_pin_in_it_keeps_both() {
    for top in [0.5, 0.9, 3.0] {
        let part = Counterbore { top, ..PINNED };
        let (mut before, mut after) = (Session::default(), Session::default());
        Counterbore::block(&mut before);
        part.cut(&mut before);
        run(&mut before, "solid.fillet", part.fillet("curvature"));
        Counterbore::block(&mut after);
        run(&mut after, "solid.fillet", part.fillet("curvature"));
        part.cut(&mut after);
        let (got, want) = (volume(&mut before), volume(&mut after));
        assert!((got - want).abs() < 1e-5, "{top}: {got} against {want}");
    }
}

/// #38036: a pin that touches the counterbore's wall, on the side by the wall and on the far one,
/// takes nothing from the counterbore, so the part's volume is the formula's. The round builds it
/// or says why not and leaves the part as it was; it never gives another part.
#[test]
fn a_round_over_a_pin_touching_its_counterbores_wall_is_right_or_refused() {
    for aside in [-0.6, 0.6] {
        let part = Counterbore { aside, ..PINNED };
        let mut s = Session::default();
        Counterbore::block(&mut s);
        part.cut(&mut s);
        let before = volume(&mut s);
        let made = s.execute("solid.fillet", &part.fillet("constant"));
        let now = volume(&mut s);
        match made {
            Ok(_) => assert!((now - part.want()).abs() < 1e-5, "{aside}: {now} against {}", part.want()),
            Err(e) => {
                assert!(e.to_string().contains("inside its band"), "{aside}: {e}");
                assert!((now - before).abs() < 1e-9, "{aside}: {now} against {before}");
            }
        }
    }
}

/// #38036: a counterbore 4 deep whose far side is where the round of 3 ends, or 0.01 short of it,
/// with a pin 5 over the block in it: 16800, the fill `(1 - pi/4) 9 40` less about 0.699 over the
/// counterbore, less `4 pi`, and the pin's `0.16 pi 9`, 16868.515 where they touch. The pin is
/// taller than the counterbore is deep, so the two read as one boss, and the round with the wall
/// carried on, where nothing closes the counterbore, let that go and filled it round the pin,
/// 16879.680. The round builds the part or refuses it and leaves it as it was.
#[test]
fn a_round_that_ends_at_a_pinned_counterbores_side_is_right_or_refused() {
    for off in [2.0, 1.99] {
        let part = Counterbore { round: 3.0, bore: 1.0, deep: 4.0, off, pin: 0.4, top: 5.0, aside: 0.0 };
        let mut s = Session::default();
        Counterbore::block(&mut s);
        part.cut(&mut s);
        let before = volume(&mut s);
        let made = s.execute("solid.fillet", &part.fillet("constant"));
        let now = volume(&mut s);
        match made {
            Ok(_) => assert!((now - part.want()).abs() < 1e-5, "{off}: {now} against {}", part.want()),
            Err(e) => assert!((now - before).abs() < 1e-9, "{off}: {now} against {before} after {e}"),
        }
    }
}

/// What of a pin of radius `pin` on the block, its middle `off` from the wall and its top `top` over
/// the block, stands out of a round of `r`: `top` less the round's height where that is lower,
/// summed over the circle's half angle.
fn out_of_the_round(r: f64, pin: f64, off: f64, top: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - pin * a.det_cos();
            let height = if t < r { r - (r * r - (r - t) * (r - t)).sqrt() } else { 0.0 };
            2.0 * pin * pin * a.det_sin() * a.det_sin() * (top - height).max(0.0) * step
        })
        .sum()
}

/// #38046, review: a pin of radius 0.5 on the block, 1.5 from the wall, its far side out of a round
/// of 4 that a slot 3 wide reaches into from 3.8 on. The round is 0.878 high over the pin's middle
/// and 0.536 at its far side. The pin comes back whole: 16800, less the slot's 3 x 2.7 x 4 in the
/// block, the round's fill less what of it stands over the slot, and what of the pin stands out of
/// it. A pin 0.6 high or more was refused for the piece the round takes off it.
#[test]
fn a_round_over_a_part_of_a_low_pin_beside_a_slot_builds() {
    // over the slot's 0.2 inside the round, `4 - sqrt(16 - u^2)` at `u` in from the round's end
    let u = 0.2_f64;
    let under = (u * (16.0 - u * u).sqrt() + 16.0 * (u / 4.0).det_asin()) / 2.0;
    let over_slot = 3.0 * (4.0 * u - under);
    for (top, volume_by_hand) in [(0.5, 16_904.944_175), (0.6, 16_904.945_364), (0.7, 16_904.955_533), (0.85, 16_904.994_609)] {
        let want = 16_800.0 - 32.4 + (1.0 - PI / 4.0) * 640.0 - over_slot + out_of_the_round(4.0, 0.5, 1.5, top);
        assert!((want - volume_by_hand).abs() < 1e-5, "{top}: {want}");
        for kind in ["constant", "chord"] {
            let mut s = Session::default();
            Counterbore::block(&mut s);
            run(&mut s, "solid.cylinder", json!({"base": [10, -11.5, 9], "radius": 0.5, "height": 1.0 + top, "axis": "Z", "operation": "join"}));
            run(&mut s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
            run(&mut s, "solid.fillet", PINNED.fillet(kind));
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-5, "{kind}, {top}: {got} against {want}");
        }
    }
}

/// #36825, #38036: a pin on the block itself beside a counterbore with a pin in it. One the round
/// covers in part comes back whole. One well over the round, which the round would remove, is built
/// right or refused with the part as it was: only the pin in the counterbore stands clear of the
/// face the round's fill is kept over.
#[test]
fn a_pin_on_the_face_beside_a_pinned_counterbore_is_never_lost() {
    for top in [0.9, 1.2, 3.0] {
        let mut s = Session::default();
        Counterbore::block(&mut s);
        PINNED.cut(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [30, -11.4, 9], "radius": 0.4, "height": 1.0 + top, "axis": "Z", "operation": "join"}));
        let before = volume(&mut s);
        let made = s.execute("solid.fillet", &PINNED.fillet("constant"));
        let now = volume(&mut s);
        let want = PINNED.want() + out_of_the_round(4.0, 0.4, 1.4, top);
        match made {
            Ok(_) => assert!((now - want).abs() < 1e-5, "{top}: {now} against {want}"),
            Err(e) => {
                assert!(top > 1.0 && e.to_string().contains("inside its band"), "{top}: {e}");
                assert!((now - before).abs() < 1e-9, "{top}: {now} against {before}");
            }
        }
    }
}

/// #38036: a low pin on the block that the round covers whole, beside a counterbore with a pin in
/// it. The part is the one the round makes without the low pin: what the round adds over the low pin
/// is kept with the rest. So it is where the round is made again without the pin in the counterbore,
/// one 1.2 or 3 over the block.
#[test]
fn a_low_pin_beside_a_pinned_counterbore_gets_no_hollow_over_it() {
    for (top, kind) in [(0.9, "constant"), (0.9, "chord"), (1.2, "constant"), (3.0, "chord")] {
        let part = Counterbore { top, ..PINNED };
        let mut s = Session::default();
        Counterbore::block(&mut s);
        part.cut(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [30, -11, 9], "radius": 0.4, "height": 1.2, "axis": "Z", "operation": "join"}));
        run(&mut s, "solid.fillet", part.fillet(kind));
        let got = volume(&mut s);
        assert!((got - part.want()).abs() < 1e-5, "{kind}, {top}: {got} against {}", part.want());
    }
}

/// `fillet-pin-in-counterbore-lost-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the part of #38036 with its pin 3 over the block. The round filled the counterbore and
/// removed the pin with no error, `16800 + (1 - pi/4) 4^2 40`; 0.70.0 refused it. Opened, it is
/// shown as saved. The rebuild says it came out differently and keeps the saved one. Undo shows
/// the rebuild: the counterbore open and the pin whole.
#[test]
fn a_round_0_69_0_lost_a_pinned_counterbore_to_says_so_when_opened() {
    let lost = 16_800.0 + (1.0 - PI / 4.0) * 16.0 * 40.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-pin-in-counterbore-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - lost).abs() < 1e-5, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - lost).abs() < 1e-5, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let want = Counterbore { top: 3.0, ..PINNED }.want();
    assert!((volume(&mut s) - want).abs() < 1e-5, "rebuilt: {} against {want}", volume(&mut s));
}

/// `chord-and-g2-rounds-lost-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --save`): "Pinned", whose chord round removed its pin, and "Drilled",
/// whose G2 round filled its hole, both saved with no error as the block with its round alone,
/// `9000 + (1 - pi/4) 2.5^2 20`. Opened, both are shown as saved. The rebuild says both came out
/// differently and keeps the saved ones. Undo shows the rebuild: the chord round with its pin
/// standing in it, and the G2 round with the hole through it.
#[test]
fn rounds_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let lost = 9000.0 + fill();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chord-and-g2-rounds-lost-pin-and-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    for name in ["Pinned", "Drilled"] {
        assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{name} as saved: {}", volume_of(&mut s, name));
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("Drilled") && said.contains("came out differently"), "{said}");
    for name in ["Pinned", "Drilled"] {
        assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{name} kept: {}", volume_of(&mut s, name));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Chord round"), None);
    assert_eq!(error_of(&s, "G2 round"), None);
    // the pin stands 6 over the block; the hole takes 4 of its circle below the block's top and
    // its piece of the round, which is not the circle's here but within 0.05 of it
    let circle = PI * 0.25;
    let pinned = volume_of(&mut s, "Pinned");
    assert!((pinned - (lost + 6.0 * circle - over_hole(1.0))).abs() < 1e-5, "{pinned}");
    let drilled = volume_of(&mut s, "Drilled");
    assert!((drilled - (lost - 4.0 * circle - over_hole(1.0))).abs() < 0.05, "{drilled}");
}

/// How much of a pin of radius 0.5, `height` high and `off` from the wall, lies under a circular
/// round: the lower of the pin's height and the round's, `R - sqrt(R^2 - (R - t)^2)` at `t` from
/// the wall (none past `R`), over the pin's circle, summed over its half angle.
fn under_round(off: f64, height: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - 0.5 * a.det_cos();
            let round = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * 0.25 * a.det_sin() * a.det_sin() * height.min(round) * step
        })
        .sum()
}

/// #36825, #38335: a pin 0.5 high whose middle is 1 from the wall. The round of [`R`] is 0.5 high
/// at the pin's middle and `R - sqrt(R^2 - 1)` = 0.209 at its far side, so a piece of the pin
/// stands out of it. The piece was removed with no message. The round of a concave edge only adds
/// material, so it keeps the piece: it adds its fill less the part of the pin under it, 26.486
/// here (26.433 without the piece). A chord of `R sqrt(2)` is the same circle.
#[test]
fn rounds_keep_the_piece_of_a_short_pin_that_stands_out() {
    for (kind, size) in [("constant", R), ("chord", R * 2f64.sqrt())] {
        for (off, height) in [(1.0, 0.5), (1.0, 0.35), (1.3, 0.3)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            let added = volume(&mut s) - before;
            let want = fill() - under_round(off, height);
            assert!((added - want).abs() < 1e-5, "{kind}, {off} from the wall, {height} high: {added} against {want}");
        }
    }
}

/// #38335: the same on a part 400 long, whose curvature-continuous rounds came back up to 4200 mm³
/// too small, with no message: the space between the pin's top and the round was left open. The
/// round is refused, or the part is the one made with the round first and the pin joined after.
#[test]
fn a_wide_round_that_gets_a_pins_piece_back_loses_nothing_of_itself() {
    let part = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, -300, 0], "length": 400, "width": 300, "height": 120, "operation": "new", "body_name": "P"}));
        run(s, "solid.box", json!({"corner": [0, -100, 120], "length": 400, "width": 100, "height": 140, "operation": "join", "targets": ["P"]}));
    };
    // the pin's radius, how far its middle is from the wall, its height over the step, the round
    for (radius, off, height, size) in [(14.8153, 39.5536, 0.50655, 57.9), (12.3618, 21.9595, 9.59292, 56.5), (15.3808, 19.0833, 12.78538, 58.2)] {
        let pin = json!({"base": [200, -100.0 - off, 100], "radius": radius, "height": 20.0 + height, "axis": [0, 0, 1], "operation": "join", "targets": ["P"]});
        let round = json!({"edges": [[70, -100, 120]], "radius": size, "type": "curvature"});
        let mut first = Session::default();
        part(&mut first);
        run(&mut first, "solid.fillet", round.clone());
        run(&mut first, "solid.cylinder", pin.clone());
        let want = volume(&mut first);
        let mut s = Session::default();
        part(&mut s);
        run(&mut s, "solid.cylinder", pin);
        let before = volume(&mut s);
        match s.execute("solid.fillet", &round) {
            Ok(_) => assert!((volume(&mut s) - want).abs() < 1e-7 * want, "a pin of {radius}: {} against {want}", volume(&mut s)),
            Err(e) => {
                assert!(e.to_string().contains("boss inside its band"), "a pin of {radius}: {e}");
                assert!((volume(&mut s) - before).abs() < 1e-9 * before, "the part is as it was");
            }
        }
    }
}

/// #36825: a pin 0.3 high and 1.6 from the wall, where the round is only 0.168 high at its middle:
/// its top stands clear of the round there. The round adds its fill less the overlap with the pin.
#[test]
fn a_round_keeps_the_middle_of_a_short_pin() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    pin(&mut s, 1.6, 0.3);
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": R}));
    let want = before + fill() - under_round(1.6, 0.3);
    assert!((volume(&mut s) - want).abs() < 1e-5, "{} against {want}", volume(&mut s));
}

/// #36825: a pin the round covers all over builds as before with every type, however little the
/// round clears its far side by: 0.18 high under 0.209 there, and 0.39 under 0.429. The round adds
/// its fill less the pin.
#[test]
fn rounds_over_a_pin_they_cover_all_over_build_as_before() {
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        for (off, height) in [(1.0, 0.18), (0.6, 0.39)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            let added = volume(&mut s) - before;
            let want = fill() - PI * 0.25 * height;
            assert!((added - want).abs() < 1e-5, "{kind}, {off} from the wall, {height} high: {added} against {want}");
        }
    }
}

/// `fillet-short-pin-piece-lost-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the pin of the tests above, 0.5 high and 1 from the wall, and a constant round, which
/// removed its piece with no error, `9000 + (1 - pi/4) 2.5^2 20`. Opened, it is shown as saved.
/// The rebuild says it came out differently and keeps the saved one. Undo shows the rebuild, with
/// the piece: the pin's volume and what the round adds round it more.
#[test]
fn a_round_0_69_0_lost_a_piece_of_a_pin_to_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-short-pin-piece-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - (9000.0 + fill())).abs() < 1e-5, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - (9000.0 + fill())).abs() < 1e-5, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let want = 9000.0 + PI * 0.25 * 0.5 + fill() - under_round(1.0, 0.5);
    assert!((volume(&mut s) - want).abs() < 1e-5, "the piece there: {} against {want}", volume(&mut s));
}

/// `fillet-pin-touches-counterbore-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --allow-errors --save`): the first part of [`TOUCHING_PINS`], its G2 round
/// made at 0.5, short of the counterbore, and changed to 4 (`r`), which 0.69.0 refused. The part
/// was saved with no round: the block and its wall `12000 + 4800`, less the counterbore
/// `pi 1.715^2 1.368`, and the pin above its floor `pi 1.058155^2 2.787`. Opened, it is shown as
/// saved, with the refusal. The rebuild says it came out differently and keeps the saved one. Undo
/// shows the rebuild, with the round.
#[test]
fn a_g2_round_over_a_touching_pin_refused_by_0_69_0_builds_when_opened() {
    let pin = PI * 1.058_155 * 1.058_155 * 2.787;
    let sharp = 16_800.0 - PI * 1.715 * 1.715 * 1.368 + pin;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-pin-touches-counterbore-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(error_of(&s, "Fillet1").is_some_and(|e| e.contains("carried on")), "0.69.0 refused it: {:?}", error_of(&s, "Fillet1"));
    assert!((volume(&mut s) - sharp).abs() < 1e-5, "as saved: {} against {sharp}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "P");
    assert!((volume(&mut s) - sharp).abs() < 1e-5, "kept: {} against {sharp}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error_of(&s, "Fillet1"), None);
    // as in the test of the three parts: the part with its hole and round alone, and the pin
    let round = 16_924.516_188 + pin;
    assert!((volume(&mut s) - round).abs() < 1e-4, "the rebuild: {} against {round}", volume(&mut s));
}
