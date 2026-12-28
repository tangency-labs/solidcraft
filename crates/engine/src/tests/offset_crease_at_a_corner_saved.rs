//! Offset Face on a wall beside an inside corner where the top and bottom change slope (#41176).

use super::*;

/// The integral of `f` from `a` to `b`, by Gauss's rule of four points on eight pieces.
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let step = (b - a) / 16.0;
    let points = [(0.339_981_043_584_856_3, 0.652_145_154_862_546_1), (0.861_136_311_594_052_6, 0.347_854_845_137_453_9)];
    (0..8)
        .map(|i| a + step * (2.0 * f64::from(i) + 1.0))
        .flat_map(|middle| points.map(|(at, weight)| weight * (f(middle - at * step) + f(middle + at * step))))
        .sum::<f64>()
        * step
}

/// A plane sketch looked at along y, with x to the right and z up.
fn seen_from_the_front(s: &mut Session, name: &str) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
}

/// Half of a folded top or bottom, from the fold at x = 20: its height and slope there, and its
/// radius, 0 where it is flat and less than 0 where it bulges up.
#[derive(Clone, Copy)]
struct Half(f64, f64, f64);

impl Half {
    fn at(self, x: f64) -> f64 {
        let Half(z, slope, r) = self;
        if r == 0.0 {
            return z + slope * (x - 20.0);
        }
        let long = (1.0 + slope * slope).sqrt();
        let (x0, z0) = (20.0 - r * slope / long, z + r / long);
        z0 - (r * r - (x - x0) * (x - x0)).sqrt().copysign(r)
    }

    fn draw(self, s: &mut Session, from: f64, to: f64) {
        let [a, b, c] = [from, (from + to) / 2.0, to].map(|x| [x, self.at(x)]);
        if self.2 == 0.0 {
            run(s, "sketch.line", json!({"points": [a, c]}));
        } else {
            run(s, "sketch.arc.three_point", json!({"start": a, "through": b, "end": c}));
        }
    }
}

/// A folded slab: walls y = 0 (x < 20) and y = `m` (x - 20) in front, y = 30 behind, x from 0 to 40,
/// between the halves `down` and `up`, which meet at x = 20.
fn folded(m: f64, up: [Half; 2], down: [Half; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plan"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [40, 20.0 * m], [40, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plan", "distance": 400, "direction": "symmetric", "operation": "new", "body_name": "Block"}));
    seen_from_the_front(&mut s, "Side");
    for [left, right] in [up, down] {
        left.draw(&mut s, -6.0, 20.0);
        right.draw(&mut s, 20.0, 46.0);
    }
    for (x, k) in [(-6.0, 0), (46.0, 1)] {
        run(&mut s, "sketch.line", json!({"points": [[x, down[k].at(x)], [x, up[k].at(x)]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let slab = json!({"sketch": "Side", "profiles": "all", "distance": 300, "direction": "symmetric", "operation": "new", "body_name": "Slab"});
    run(&mut s, "solid.extrude", slab);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Slab"], "operation": "intersect", "keep_tools": false}));
    s
}

/// A wall moved beside a bottom that folds by less than half a degree, under a top with a clear
/// fold: refused or right. The two ends of the edge between the walls were cut by different rules,
/// which built a body 0.59 mm³ too small without a word (#41176).
///
/// Test change (scx port, pin 1551075095): main took #41177 out again (#42211) with this file's ten
/// tests and its fixture. This one stays, since scx never builds the wrong body here. The nine
/// others asked for moves that scx refuses (PF10432, PF10592) and went with main's.
#[test]
fn a_wall_beside_a_fold_that_is_all_but_flat_is_refused_or_right() {
    let (m, d) = (-3.9763029021029066 / 20.0, -2.567);
    let up = [Half(44.32812031296116, 4.136452254403045 / 26.0, 0.0), Half(44.32812031296116, 26.92904644140214 / 26.0, 0.0)];
    let down = [Half(0.0, 9.621244742847669 / 26.0, 0.0), Half(0.0, 9.406889101018589 / 26.0, 0.0)];
    let mut s = folded(m, up, down);
    let pick = [10.0, 0.0, (up[0].at(10.0) + down[0].at(10.0)) / 2.0];
    // the walls y = 2.567 and y = `m` (x - 20) meet at `corner`
    let corner = 20.0 - d / m;
    let section = |x: f64| {
        let half = usize::from(x > 20.0);
        (30.0 - f64::min(-d, m * (x - 20.0))) * (up[half].at(x) - down[half].at(x))
    };
    let want = integral(0.0, corner, section) + integral(corner, 20.0, section) + integral(20.0, 40.0, section);
    assert!((want - 58_988.497_981).abs() < 1e-5, "{want}");
    if s.execute("solid.offset_face", &json!({"faces": [pick], "distance": d})).is_ok() {
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-7, "{got}, not {want}");
    }
}
