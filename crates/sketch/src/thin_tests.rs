//! Thin walls against areas worked out by hand: a wall along a chain covers its length times
//! the thickness, less what corners overlap and plus what mitres add.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::{WallCorners, WallEnds, WallProfile, WallShape, thin_wall_profile, thin_wall_regions};

fn line(a: [f64; 2], b: [f64; 2]) -> Vec<Seg2> {
    vec![Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }]
}

fn area(curves: &[Vec<Seg2>], inside: f64, outside: f64) -> f64 {
    let regions = thin_wall_regions(curves, inside, outside).unwrap_or_else(|e| panic!("wall: {e}"));
    regions.iter().map(|r| r.area()).sum()
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * (1.0 + b.abs()), "{a} != {b}");
}

/// A 40 × 20 rectangle, its sides listed in any order and drawn either way.
fn rectangle() -> Vec<Vec<Seg2>> {
    vec![line([0.0, 0.0], [40.0, 0.0]), line([40.0, 20.0], [0.0, 20.0]), line([40.0, 0.0], [40.0, 20.0]), line([0.0, 0.0], [0.0, 20.0])]
}

#[test]
fn a_rectangle_makes_a_ring_on_either_side_or_centred() {
    let regions = thin_wall_regions(&rectangle(), 1.0, 1.0).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 1);
    // The mitred corners keep straight sides: four lines outside, four inside.
    assert_eq!(regions[0].outer.segs.len(), 4);
    assert_eq!(regions[0].holes[0].segs.len(), 4);
    close(area(&rectangle(), 1.0, 1.0), 42.0 * 22.0 - 38.0 * 18.0);
    close(area(&rectangle(), 2.0, 0.0), 40.0 * 20.0 - 36.0 * 16.0);
    close(area(&rectangle(), 0.0, 2.0), 44.0 * 24.0 - 40.0 * 20.0);
    close(area(&rectangle(), 0.5, 1.5), 43.0 * 23.0 - 39.0 * 19.0);
}

#[test]
fn an_open_corner_has_its_inside_where_it_bends() {
    // (0,0) → (10,0) → (10,10) turns left: the inside is toward the triangle it closes.
    let l = vec![line([0.0, 0.0], [10.0, 0.0]), line([10.0, 10.0], [10.0, 0.0])];
    close(area(&l, 1.0, 1.0), 40.0);
    close(area(&l, 2.0, 0.0), 20.0 + 20.0 - 4.0);
    close(area(&l, 0.0, 2.0), 20.0 + 20.0 + 4.0);
    let inside = thin_wall_regions(&l, 2.0, 0.0).unwrap();
    assert!(inside[0].contains(Vec2::new(5.0, 1.0)) && !inside[0].contains(Vec2::new(5.0, -1.0)));
}

/// Every corner of the wall's outlines lies in the closed area `inside`, within rounding.
fn stays_within(regions: &[Region2], inside: impl Fn(Vec2) -> bool) {
    for r in regions {
        for lp in std::iter::once(&r.outer).chain(&r.holes) {
            for p in lp.polyline(1e-4) {
                assert!(inside(p), "the wall reaches out to {p:?}");
            }
        }
    }
}

#[test]
fn walls_inside_sharp_corners_stay_inside_the_outline() {
    // #7589: at corners sharper than a right angle a band's square end reached past the next
    // side, out of the outline; the two bands now meet in a mitre on the corner's bisector.
    let triangle = vec![line([0.0, 0.0], [20.0, 0.0]), line([20.0, 0.0], [0.0, 10.0]), line([0.0, 10.0], [0.0, 0.0])];
    let regions = thin_wall_regions(&triangle, 1.0, 0.0).unwrap();
    stays_within(&regions, |p| p.x >= -1e-9 && p.y >= -1e-9 && p.x / 20.0 + p.y / 10.0 <= 1.0 + 1e-9);
    // The opening is the triangle shrunk about its incircle's centre.
    let r = 200.0 / (30.0 + 500f64.sqrt());
    close(area(&triangle, 1.0, 0.0), 100.0 * (1.0 - ((r - 1.0) / r).det_powi(2)));
    assert_eq!((regions[0].outer.segs.len(), regions[0].holes[0].segs.len()), (3, 3));

    // A parallelogram with 80° corners; its opening is a parallelogram 2 mm narrower each way.
    let (c, s) = (80f64.to_radians().det_cos(), 80f64.to_radians().det_sin());
    let p = [[0.0, 0.0], [20.0, 0.0], [20.0 + 10.0 * c, 10.0 * s], [10.0 * c, 10.0 * s]];
    let sides: Vec<Vec<Seg2>> = (0..4).map(|k| line(p[k], p[(k + 1) % 4])).collect();
    let regions = thin_wall_regions(&sides, 1.0, 0.0).unwrap();
    stays_within(&regions, |q| q.y >= -1e-9 && q.y <= 10.0 * s + 1e-9);
    let (h1, h2) = (10.0 * s, 20.0 * s);
    close(area(&sides, 1.0, 0.0), (h1 * h2 - (h1 - 2.0) * (h2 - 2.0)) / s);

    // A segment of a circle (chord and arc meeting at 60°): the opening is the segment of the
    // circle 1 mm smaller above the chord 1 mm higher, so the line's and the arc's walls meet
    // where their inner sides cross.
    let a = Vec2::new(75f64.sqrt(), 5.0);
    let cap = vec![
        vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: PI / 6.0, sweep: 2.0 * PI / 3.0 }],
        vec![Seg2::Line { a: Vec2::new(-a.x, 5.0), b: a }],
    ];
    let regions = thin_wall_regions(&cap, 1.0, 0.0).unwrap();
    stays_within(&regions, |q| q.y >= 5.0 - 1e-9 && q.len() <= 10.0 + 1e-9);
    let segment = |r: f64, d: f64| r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    close(area(&cap, 1.0, 0.0), segment(10.0, 5.0) - segment(9.0, 6.0));
}

fn v(p: [f64; 2]) -> Vec2 {
    Vec2::new(p[0], p[1])
}

/// #15246's eye as `sketch.insert_svg` builds it: ten cubics end to end in a closed curve
/// 35.198 mm long, drawn counter-clockwise, that turns by 0.0165° to 13.5° where they meet
/// (to the right, toward the outside, at nine joints, and to the left at one).
fn eye() -> Vec<Vec<Seg2>> {
    let p = [
        [-54.790763141449986, -53.14733414819793],
        [-56.380451835902065, -52.643633155083336],
        [-58.29869570096665, -52.478519551531235],
        [-60.025909396858324, -52.95713999727084],
        [-61.07553030450207, -53.159456412762495],
        [-62.239267702702065, -53.24765633769792],
        [-63.07361391204374, -53.99463864035002],
        [-64.19555039795206, -54.59949784121045],
        [-64.52870366891665, -55.981017992450035],
        [-64.52452357768749, -57.16398381030419],
        [-64.55921833488956, -58.605697275243756],
        [-64.09731825406665, -60.09840785317917],
        [-63.05480350151248, -61.126292286431266],
        [-62.32454156377706, -62.00327542631041],
        [-61.442124305299984, -62.80794298792503],
        [-60.32394990149791, -63.135662140291686],
        [-59.225003917349994, -63.480937675820854],
        [-58.011523433522896, -63.30077574384376],
        [-56.991581173606235, -62.79749275985208],
        [-56.27762159166457, -62.53790909452084],
        [-55.473790048295825, -62.22273021584169],
        [-55.15652112400208, -61.46738773073125],
        [-54.291660248687506, -59.972587107181255],
        [-53.14965932487917, -58.48823671170416],
        [-53.10367832135833, -56.68703540105625],
        [-53.0280186701104, -56.00860659456251],
        [-53.06898356415624, -55.28461479367081],
        [-53.48782870531875, -54.716122386504196],
        [-53.84480849628957, -54.13425368740417],
        [-54.17001959391874, -53.34421644509166],
    ];
    let q = |i: usize| v(p[i % 30]);
    (0..10).map(|k| vec![Seg2::Cubic { p0: q(3 * k), p1: q(3 * k + 1), p2: q(3 * k + 2), p3: q(3 * k + 3) }]).collect()
}

/// #15246's arrow as `sketch.insert_svg` builds it: seven lines and four rounded shoulder
/// curves (quadratic, as its cubics with one handle of no length come in), with two notches of
/// 107° and 108°, a 112° tip, and two joints between shoulder curves that turn by 0.02° and
/// 0.04°.
fn arrow() -> Vec<Vec<Seg2>> {
    vec![
        vec![Seg2::Line { a: v([56.94098536856046, -69.28875642962501]), b: v([56.94098536856046, -76.04461987420416]) }],
        vec![Seg2::Line { a: v([56.94098536856046, -76.04461987420416]), b: v([82.27610029941673, -76.04461987420416]) }],
        vec![Seg2::Line { a: v([82.27610029941673, -76.04461987420416]), b: v([80.7980200407834, -80.84754469651665]) }],
        vec![Seg2::Conic {
            a: v([80.7980200407834, -80.84754469651665]),
            apex: v([80.80261814113547, -81.52848155774791]),
            b: v([81.06679990681883, -81.84533247291876]),
            w: 1.0,
        }],
        vec![Seg2::Conic {
            a: v([81.06679990681883, -81.84533247291876]),
            apex: v([81.33056366337922, -82.16218338808955]),
            b: v([82.38185660751464, -81.85034858239376]),
            w: 1.0,
        }],
        vec![Seg2::Line { a: v([82.38185660751464, -81.85034858239376]), b: v([96.4219470280396, -72.66627014279166]) }],
        vec![Seg2::Line { a: v([96.4219470280396, -72.66627014279166]), b: v([82.48761291561252, -62.95508219919168]) }],
        vec![Seg2::Conic {
            a: v([82.48761291561252, -62.95508219919168]),
            apex: v([81.48480902973543, -62.84890788197083]),
            b: v([81.00995066610216, -63.16575879714168]),
            w: 1.0,
        }],
        vec![Seg2::Conic {
            a: v([81.00995066610216, -63.16575879714168]),
            apex: v([80.53467429334592, -63.482609712312524]),
            b: v([80.5873434428334, -64.22123183250625]),
            w: 1.0,
        }],
        vec![Seg2::Line { a: v([80.5873434428334, -64.22123183250625]), b: v([82.27651830853966, -69.28875642962501]) }],
        vec![Seg2::Line { a: v([82.27651830853966, -69.28875642962501]), b: v([56.94098536856046, -69.28875642962501]) }],
    ]
}

/// #15246's wave: a straight start and twelve cubics, tangent at every joint, left open.
fn wave() -> Vec<Vec<Seg2>> {
    let p = [
        [-0.8778204654058828, -23.710139435634414],
        [-1.8162523145349536, -22.377106366122984],
        [-1.3798501493613389, -20.85973101439335],
        [0.022572525920700144, -20.1273779511747],
        [1.126492615194089, -19.55090462884669],
        [2.2509824460142207, -18.153535962308396],
        [0.7273369463588092, -17.33841697067937],
        [-0.510250962558102, -16.67633290414501],
        [-2.4140062443336423, -15.276374926842248],
        [-1.0755390591784448, -13.85597783275405],
        [-0.10558249300372756, -12.826648534832872],
        [1.0558926014198926, -11.887569970498797],
        [1.317984707948103, -10.47218899329855],
        [1.634794098371709, -8.761317229384082],
        [-1.8074741126556608, -8.32863505027034],
        [-1.308788493658302, -6.542479434339541],
        [-0.9171531089866247, -5.139748505112084],
        [0.5220941643600251, -4.457028845067183],
        [1.196761883557061, -3.2510707472459317],
        [2.146639147391175, -1.5531798512350958],
        [-1.0441883287200948, -0.8454246976926642],
        [-1.6093374962259321, 0.7116615811233109],
        [-2.2194107512823606, 2.39252169583126],
        [0.8876060674870478, 2.897871800080932],
        [1.1528708608951825, 4.519312296226006],
        [1.4463136979247118, 6.3129920874650765],
        [-1.4801724867885615, 6.942932764562143],
        [-1.66409677207152, 8.78593770504525],
        [-1.854673436599864, 10.695602509375867],
        [2.1498240891316764, 11.75506088316096],
        [0.7749900565846538, 13.503595622522191],
        [-0.3164743887899918, 14.891736630335025],
        [-1.6632795911791503, 15.740602089987103],
        [-0.527528290970701, 17.83208647279194],
        [-0.38247891144073853, 18.099194696191525],
        [-0.23784754165003377, 18.365884909851808],
        [-0.09321617185935117, 18.63299313325137],
    ];
    let mut curves: Vec<Vec<Seg2>> =
        (0..12).map(|k| vec![Seg2::Cubic { p0: v(p[3 * k]), p1: v(p[3 * k + 1]), p2: v(p[3 * k + 2]), p3: v(p[3 * k + 3]) }]).collect();
    curves.push(vec![Seg2::Line { a: v(p[0]), b: v([-0.014351731459775863, -24.936688148689672]) }]);
    curves
}

/// How far `p` is from the nearest of `curves`.
fn distance(curves: &[Vec<Seg2>], p: Vec2) -> f64 {
    curves.iter().flatten().map(|s| s.point_at(s.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min)
}

/// The turn (radians, counter-clockwise positive) at each joint of a chain of curves that
/// follow each other end to end (the last back to the first when `closed`).
fn turns(curves: &[Vec<Seg2>], closed: bool) -> Vec<f64> {
    let segs: Vec<Seg2> = curves.iter().flatten().copied().collect();
    let n = segs.len();
    (0..if closed { n } else { n - 1 })
        .map(|i| {
            segs[i].end_tangent().cross(segs[(i + 1) % n].start_tangent()).det_atan2(segs[i].end_tangent().dot(segs[(i + 1) % n].start_tangent()))
        })
        .collect()
}

/// A wall that is one sound outline: one region, no edge shorter than a micrometre, no corner
/// of a loop within a micrometre of another that is not its neighbour, no two corners nearer
/// than a tenth of the wall's thickness unless they are less than the thickness apart along
/// the loop (a slit or a notch into the wall), and every point of every loop as far from the
/// curves as a side of the wall is: `near` to `far` (mm), within a micrometre.
fn sound_wall(regions: &[Region2], curves: &[Vec<Seg2>], thickness: f64, near: f64, far: f64, what: &str) {
    assert_eq!(regions.len(), 1, "{what}: one region");
    for lp in regions[0].loops() {
        let n = lp.segs.len();
        let corners: Vec<Vec2> = lp.segs.iter().map(|s| s.start()).collect();
        let lengths: Vec<f64> = lp.segs.iter().map(|s| s.length()).collect();
        let total: f64 = lengths.iter().sum();
        let mut along = 0.0;
        for i in 0..n {
            assert!(lengths[i] > 1e-3, "{what}: an edge of {} mm at {:?}", lengths[i], corners[i]);
            assert!(lp.segs[i].end().dist(corners[(i + 1) % n]) <= 1e-6, "{what}: the outline is open at {:?}", corners[i]);
            let mut run = 0.0;
            for j in i + 1..n {
                run += lengths[j - 1];
                let (gap, apart) = (corners[i].dist(corners[j]), run.min(total - run));
                if j > i + 1 && (i, j) != (0, n - 1) {
                    assert!(gap > 1e-3, "{what}: the outline touches itself at {:?}", corners[i]);
                }
                assert!(gap >= thickness / 10.0 || apart < thickness, "{what}: a slit or a notch at {:?}, {gap} mm wide", corners[i]);
            }
            along += lengths[i];
        }
        assert!((along - total).abs() < 1e-9);
        for p in lp.polyline(1e-4).iter() {
            let d = distance(curves, *p);
            assert!(d > near - 1e-3 && d < far + 1e-3, "{what}: the outline is {d} mm from the curve at {p:?}, not {near} to {far}");
        }
    }
}

#[test]
fn a_closed_curve_with_slight_kinks_makes_one_ring() {
    // #15246: each side of the wall is one outline with one corner at each kink (cut where
    // the two offsets cross on the kink's inner side, mitred on its outer side), with no
    // slivers, slits, or notches where the curves meet.
    let eye = eye();
    let length: f64 = eye.iter().flatten().map(|s| s.length()).sum();
    assert!((length - 35.19818).abs() < 1e-5, "{length}");
    let turns = turns(&eye, true);
    let sharpest = turns.iter().fold(0.0f64, |m, t| m.max(t.abs()));
    assert!((sharpest.to_degrees() - 13.51).abs() < 0.01 && turns.iter().all(|t| t.abs() > 2e-4));
    // What the joints add to an outside wall of thickness 1 over a curve that turns smoothly:
    // between straight neighbours a mitre adds tan(a/2) - a/2 at a joint that turns left by a,
    // and the cut takes as much at one that turns right. An inside wall loses what an outside
    // one gains, and a centred wall gains on one side what it loses on the other.
    let kinks: f64 = turns.iter().map(|a| (a / 2.0).det_tan() - a / 2.0).sum();
    for (side, t) in [
        ("outside", 0.2),
        ("outside", 0.5),
        ("outside", 0.8),
        ("outside", 1.2),
        ("centre", 0.2),
        ("centre", 0.5),
        ("centre", 0.8),
        ("centre", 1.2),
        ("inside", 0.2),
        ("inside", 0.5),
        ("inside", 0.8),
    ] {
        let what = format!("{side} {t} mm");
        let (inside, outside, expected) = match side {
            // A band along a closed curve that turns once round: its length times the
            // thickness, plus (outside) or less (inside) a circle of the thickness as radius.
            "outside" => (0.0, t, length * t + (PI + kinks) * t * t),
            "inside" => (t, 0.0, length * t - (PI + kinks) * t * t),
            _ => (t / 2.0, t / 2.0, length * t),
        };
        let regions = thin_wall_regions(&eye, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(regions[0].holes.len(), 1, "{what}");
        // A mitre's corner is the thickness over the cosine of half the turn from the kink.
        let far = (sharpest / 2.0).det_cos().recip();
        sound_wall(&regions, &eye, t, 0.0, inside.max(outside) * far, &what);
        for p in regions[0].outer.polyline(1e-4).iter() {
            let d = distance(&eye, *p);
            assert!(d > outside - 1e-3 && d < outside * far + 1e-3, "{what}: the outer side is {d} mm from the curve at {p:?}");
        }
        for p in regions[0].holes[0].polyline(1e-4).iter() {
            let d = distance(&eye, *p);
            assert!(d > inside - 1e-3 && d < inside * far + 1e-3, "{what}: the inner side is {d} mm from the curve at {p:?}");
        }
        // The side that is the curve itself keeps its ten curves.
        if outside == 0.0 {
            assert_eq!(regions[0].outer.segs.len(), 10, "{what}");
        }
        if inside == 0.0 {
            assert_eq!(regions[0].holes[0].segs.len(), 10, "{what}");
        }
        // Within the fit's 1e-4 mm along both sides, and 1e-3 mm² for the kinks' neighbours
        // being curved, not straight.
        let area = regions[0].area();
        assert!((area - expected).abs() < 2.0 * length * 1e-4 + 1e-3, "{what}: {area} mm², not {expected}");
    }
    // An inside wall thicker than the eye's tightest bend is still refused.
    assert!(thin_wall_regions(&eye, 1.2, 0.0).is_err());
}

#[test]
fn a_wall_along_tangent_curves_has_no_corner_pieces() {
    // #15246's wave: every joint is tangent, so each side is the curves' offsets end to end,
    // and the only straight edges are the two square ends and the two sides of the straight
    // start.
    let wave = wave();
    let length: f64 = wave.iter().flatten().map(|s| s.length()).sum();
    for t in [0.8, 1.599981] {
        let what = format!("{t} mm");
        let regions = thin_wall_regions(&wave, t / 2.0, t / 2.0).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(regions[0].holes.is_empty(), "{what}");
        assert_eq!(regions[0].outer.segs.iter().filter(|s| matches!(s, Seg2::Line { .. })).count(), 4, "{what}");
        // Square ends: the outline is as far from the curve as half the thickness, up to the
        // ends' corners.
        sound_wall(&regions, &wave, t, 0.0, t / 2.0, &what);
        for s in regions[0].outer.segs.iter().filter(|s| !matches!(s, Seg2::Line { .. })) {
            for p in s.polyline(1e-4) {
                assert!(distance(&wave, p) > t / 2.0 - 1e-3, "{what}: the wall is thinner at {p:?}");
            }
        }
        let area = regions[0].area();
        assert!((area - length * t).abs() < 2.0 * length * 1e-4, "{what}: {area} mm², not {}", length * t);
    }
}

#[test]
fn an_outline_with_sharp_and_rounded_corners_is_one_ring() {
    // #15246's arrow: one closed curve, so one ring. The union of bands split it in two where
    // two shoulder curves meet at 0.02° and 0.04° (before #8175), or left a slit through it
    // there (since). Its outer side is cut at the two notches and mitred at the other corners.
    let arrow = arrow();
    let t = 0.8;
    let regions = thin_wall_regions(&arrow, 0.0, t).unwrap();
    assert_eq!(regions[0].holes.len(), 1);
    // The hole is the arrow itself, curve for curve.
    assert_eq!(regions[0].holes[0].segs.len(), 11);
    let turns = turns(&arrow, true);
    let sharpest = turns.iter().fold(0.0f64, |m, a| m.max(*a));
    assert!((sharpest.to_degrees() - 112.0).abs() < 1.0, "{}", sharpest.to_degrees());
    sound_wall(&regions, &arrow, t, 0.0, t / (sharpest / 2.0).det_cos(), "arrow");
    for p in regions[0].outer.polyline(1e-4).iter() {
        assert!(distance(&arrow, *p) > t - 1e-3, "the wall is thinner than {t} mm at {p:?}");
    }
    // The wall is outside the arrow: nothing of it lies inside the outline.
    let inside = Loop2 { segs: arrow.iter().flatten().copied().collect() };
    assert!(regions[0].outer.polyline(1e-2).iter().all(|p| !inside.contains(*p)));
    // Between straight neighbours a joint that turns by a to the left adds t² tan(a/2) to the
    // band along the curve (a mitre), and one that turns right takes as much (the cut); a
    // curve that turns by b adds t² b/2. The shoulder curves are short beside the wall, so
    // this holds within the fit's 1e-4 mm along the outer side and 1e-3 mm² for the corners.
    let length: f64 = arrow.iter().flatten().map(|s| s.length()).sum();
    let bends: f64 = arrow.iter().flatten().map(|s| s.start_tangent().cross(s.end_tangent()).det_atan2(s.start_tangent().dot(s.end_tangent()))).sum();
    let corners: f64 = turns.iter().map(|a| (a / 2.0).det_tan()).sum();
    let expected = length * t + t * t * (corners + bends / 2.0);
    let area = regions[0].area();
    assert!((area - expected).abs() < length * 1e-4 + 1e-3, "{area} mm², not {expected}");
}

#[test]
fn a_kinked_polyline_wall_has_one_corner_per_kink() {
    // Six lines that turn by 0.01°, 1°, 13.5°, -5°, and 60°: each side of the wall is six lines
    // (every cut and every mitre ends on the lines themselves), whatever the angle.
    let mut curves = Vec::new();
    let (mut at, mut heading, mut tans) = (Vec2::ZERO, 0.0f64, 0.0);
    for (k, turn) in [0.0f64, 0.01, 1.0, 13.5, -5.0, 60.0].iter().enumerate() {
        heading += turn.to_radians();
        tans += (turn.to_radians() / 2.0).det_tan();
        let next = at + Vec2::from_angle(heading) * (4.0 + k as f64);
        curves.push(vec![Seg2::Line { a: at, b: next }]);
        at = next;
    }
    let length: f64 = curves.iter().flatten().map(|s| s.length()).sum();
    for (inside, outside) in [(0.5, 0.5), (0.3, 0.0), (0.0, 0.3), (0.2, 0.7)] {
        let regions = thin_wall_regions(&curves, inside, outside).unwrap();
        assert_eq!(regions.len(), 1);
        assert!(regions[0].holes.is_empty());
        assert_eq!(regions[0].outer.segs.len(), 2 * 6 + 2, "{inside} + {outside}");
        // It bends left, so its inside is on the left: a joint that turns left by a takes
        // d² tan(a/2) from a side d to the left (the cut) and adds as much to one on the right
        // (the mitre).
        close(regions[0].area(), length * (inside + outside) + tans * (outside * outside - inside * inside));
    }
}

#[test]
fn joints_that_are_almost_tangent_get_no_corner_piece() {
    // A line into an arc of radius 10 that leaves it at a slight angle instead of tangent.
    for (angle, tol) in [(1e-8f64, 1e-6), (1e-3, 1e-3)] {
        let curves = vec![
            line([-10.0, 0.0], [0.0, 0.0]),
            vec![Seg2::Arc { center: Vec2::from_angle(PI / 2.0 + angle) * 10.0, radius: 10.0, start: -PI / 2.0 + angle, sweep: 1.0 }],
        ];
        for (inside, outside) in [(0.5, 0.5), (1.0, 0.0), (0.0, 1.0)] {
            let regions = thin_wall_regions(&curves, inside, outside).unwrap();
            assert_eq!(regions.len(), 1);
            // Two sides of a line and an arc each, and two square ends.
            assert_eq!(regions[0].outer.segs.len(), 6, "{angle} rad, {inside} + {outside}");
            assert!(regions[0].outer.segs.iter().all(|s| s.length() > 0.5));
            // A band along an arc of radius r that turns left by b: its length times the
            // thickness, less b/2 (r² - (r - d)²) - b r d = -b d²/2 on the inside, plus as much
            // outside; the joint adds or takes less than its angle times the thickness squared.
            let expected = 20.0 * (inside + outside) + 0.5 * (outside * outside - inside * inside);
            assert!((regions[0].area() - expected).abs() < tol + 2.0 * angle, "{angle} rad: {} mm², not {expected}", regions[0].area());
        }
    }
}

#[test]
fn walls_that_run_into_each_other_or_themselves_are_still_one_region() {
    // Two rings whose walls overlap: one ring from the inner one's inside to the outer one's
    // outside.
    let rings = vec![Loop2::circle(Vec2::ZERO, 10.0).segs, Loop2::circle(Vec2::ZERO, 10.4).segs];
    let regions = thin_wall_regions(&rings, 0.25, 0.25).unwrap();
    assert_eq!((regions.len(), regions[0].holes.len()), (1, 1));
    close(regions[0].area(), PI * (10.65f64.det_powi(2) - 9.75f64.det_powi(2)));
    // Two rings that stay apart are two rings.
    let rings = vec![Loop2::circle(Vec2::ZERO, 10.0).segs, Loop2::circle(Vec2::ZERO, 11.0).segs];
    let regions = thin_wall_regions(&rings, 0.25, 0.25).unwrap();
    assert_eq!(regions.len(), 2);
    close(regions.iter().map(|r| r.area()).sum(), PI * (10.25f64.det_powi(2) - 9.75f64.det_powi(2) + 11.25f64.det_powi(2) - 10.75f64.det_powi(2)));
    // A U whose arms are closer together than the wall is thick: a solid block.
    let u = vec![line([0.0, 10.0], [0.0, 0.0]), line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [1.0, 10.0])];
    let regions = thin_wall_regions(&u, 1.0, 1.0).unwrap();
    assert_eq!((regions.len(), regions[0].holes.len()), (1, 0));
    close(regions[0].area(), 3.0 * 11.0);
}

#[test]
fn a_wall_that_overlaps_a_huge_ring_by_a_few_um_joins_it() {
    // A circle of radius 10 m in two halves, with a 1 mm wall outside: its arcs' polylines may
    // stray from them by a millionth of the radius, 10 µm. A line 2 mm long lies 3 µm inside the
    // wall's outer edge, so its wall overlaps the ring's (CodeRabbit on #24653).
    let r = 10_000.0;
    let circle = [0.0, PI].map(|start| vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start, sweep: PI }]);
    let ring = PI * ((r + 1.0) * (r + 1.0) - r * r);
    for (y, apart) in [(r + 0.997, false), (r + 1.01, true)] {
        let curves = [circle.to_vec(), vec![line([1.0, y], [-1.0, y])]].concat();
        let regions = thin_wall_regions(&curves, 0.0, 1.0).unwrap();
        let total: f64 = regions.iter().map(|w| w.area()).sum();
        // What the line's wall shares with the ring's: under the ring's outer edge, above the line.
        let shared = if apart { 0.0 } else { 2.0 * (r + 1.0 - y) - 1.0 / (3.0 * (r + 1.0)) };
        assert_eq!(regions.len(), if apart { 2 } else { 1 }, "line at {y}");
        assert!((total - (ring + 2.0 - shared)).abs() < 1e-4, "line at {y}: {total} != {}", ring + 2.0 - shared);
    }
}

#[test]
fn a_segment_shorter_than_the_cuts_at_its_ends_is_left_out_of_the_inner_side() {
    // Two 10 mm lines with a 0.01 mm line between them, turning left by 2° at each of its
    // ends: 0.5 mm to the left, the cuts at the two corners leave nothing of the short line's
    // offset, and the long lines' offsets end where they cross each other.
    let (d, turn) = (0.5, 2f64.to_radians());
    let p0 = Vec2::new(-10.0, 0.0);
    let p1 = Vec2::ZERO;
    let p2 = p1 + Vec2::from_angle(turn) * 0.01;
    let p3 = p2 + Vec2::from_angle(2.0 * turn) * 10.0;
    let curves = vec![vec![Seg2::Line { a: p0, b: p1 }], vec![Seg2::Line { a: p1, b: p2 }], vec![Seg2::Line { a: p2, b: p3 }]];
    let regions = thin_wall_regions(&curves, d, 0.0).unwrap();
    assert_eq!((regions.len(), regions[0].holes.len()), (1, 0));
    // The three lines, a square end, the two long lines' offsets, a square end.
    assert_eq!(regions[0].outer.segs.len(), 7);
    assert_eq!(regions[0].outer.segs.iter().filter(|s| s.length() < 1.0).count(), 3);
    // The offsets y = d and the last line's meet at x where (x - p2.x) sin 2a - (d - p2.y) cos 2a = -d.
    let x = Vec2::new(p2.x + ((d - p2.y) * (2.0 * turn).det_cos() - d) / (2.0 * turn).det_sin(), d);
    let outline = [p0, p1, p2, p3, p3 + Vec2::from_angle(2.0 * turn).perp() * d, x, p0 + Vec2::new(0.0, d)];
    close(regions[0].area(), Loop2::polygon(&outline).signed_area());
    // On the other side the corners are mitred: the short line's offset stays, 0.01 mm
    // + 2 × 0.5 mm × tan 1° long.
    let regions = thin_wall_regions(&curves, 0.0, d).unwrap();
    assert_eq!(regions[0].outer.segs.len(), 8);
    close(regions[0].area(), 20.01 * d + 2.0 * d * d * (turn / 2.0).det_tan());
}

#[test]
fn a_fillet_smaller_than_the_wall_leaves_a_sharp_corner_inside() {
    // A 40 × 20 rectangle with corners rounded at 0.5 mm, drawn counter-clockwise from the
    // bottom side.
    let (w, h, r) = (40.0, 20.0, 0.5);
    let corners = [(Vec2::new(w - r, r), -PI / 2.0), (Vec2::new(w - r, h - r), 0.0), (Vec2::new(r, h - r), PI / 2.0), (Vec2::new(r, r), PI)];
    let mut curves: Vec<Vec<Seg2>> = Vec::new();
    for (k, (center, start)) in corners.iter().enumerate() {
        let (before, _) = corners[(k + 3) % 4];
        // The side before the corner starts where the corner before it ended.
        let from = before + Vec2::from_angle(*start) * r;
        let arc = Seg2::Arc { center: *center, radius: r, start: *start, sweep: PI / 2.0 };
        curves.push(vec![Seg2::Line { a: from, b: arc.start() }]);
        curves.push(vec![arc]);
    }
    let rounded = w * h - (4.0 - PI) * r * r;
    let around = 2.0 * (w + h) - 8.0 * r + 2.0 * PI * r;
    // 2 mm inside: the arcs' offsets are gone, and the opening is a plain 36 × 16 rectangle,
    // inside the outline everywhere.
    let regions = thin_wall_regions(&curves, 2.0, 0.0).unwrap();
    assert_eq!((regions.len(), regions[0].holes.len()), (1, 1));
    assert_eq!((regions[0].outer.segs.len(), regions[0].holes[0].segs.len()), (8, 4));
    close(regions[0].area(), rounded - 36.0 * 16.0);
    stays_within(&regions, |p| p.x >= -1e-9 && p.y >= -1e-9 && p.x <= w + 1e-9 && p.y <= h + 1e-9);
    // 0.25 mm inside the arcs still have offsets; outside they always do.
    close(area(&curves, 0.25, 0.0), around * 0.25 - PI * 0.25 * 0.25);
    close(area(&curves, 0.0, 2.0), around * 2.0 + PI * 4.0);
    close(area(&curves, 2.0, 2.0), around * 2.0 + PI * 4.0 + rounded - 36.0 * 16.0);
}

#[test]
fn a_step_shorter_than_the_wall_keeps_its_mitre() {
    // A 0.3 mm step up between two 10 mm lines: on the left the upper line's wall starts at
    // the mitre of the step's far corner, 1 mm back from the step, and the lower line's
    // offset ends on the step's offset run on to that mitre; the right side mirrors it.
    let step = vec![line([-10.0, 0.0], [0.0, 0.0]), line([0.0, 0.0], [0.0, 0.3]), line([0.0, 0.3], [10.0, 0.3])];
    for (inside, outside) in [(1.0, 0.0), (0.0, 1.0), (0.5, 0.5)] {
        let regions = thin_wall_regions(&step, inside, outside).unwrap();
        assert_eq!((regions.len(), regions[0].holes.len()), (1, 0));
        close(regions[0].area(), 20.3);
        // Three lines a side and two square ends.
        assert_eq!(regions[0].outer.segs.len(), 8, "{inside} + {outside}");
    }
    let left = thin_wall_regions(&step, 1.0, 0.0).unwrap();
    assert!(left[0].contains(Vec2::new(-0.5, 1.2)) && !left[0].contains(Vec2::new(-1.5, 1.2)) && !left[0].contains(Vec2::new(0.5, 0.2)));
}

#[test]
fn a_straight_wall_takes_its_side_from_the_drawn_direction() {
    let up = thin_wall_regions(&[line([0.0, 0.0], [10.0, 0.0])], 2.0, 0.0).unwrap();
    assert!(up[0].contains(Vec2::new(5.0, 1.0)));
    let down = thin_wall_regions(&[line([10.0, 0.0], [0.0, 0.0])], 2.0, 0.0).unwrap();
    assert!(down[0].contains(Vec2::new(5.0, -1.0)));
    close(area(&[line([0.0, 0.0], [10.0, 0.0])], 1.5, 0.5), 20.0);
}

/// A straight chain of several lines keeps the side its first line was drawn to far from the
/// sketch origin too: its area, summed about the origin, came out as the rounding of the
/// distance squared, which gave the straight chain a bend and the wall the other side 100 m away.
#[test]
fn a_straight_chain_far_from_the_origin_keeps_its_drawn_side() {
    for far in [0.0, 1e4, 1e5, 1e6] {
        let o = Vec2::new(far, -0.7 * far);
        let u = Vec2::new(0.6, 0.8);
        for (n, len) in [(2, 1.0), (3, 0.3)] {
            let curves: Vec<Vec<Seg2>> =
                (0..n).map(|i| vec![Seg2::Line { a: o + u * (len * f64::from(i)), b: o + u * (len * f64::from(i + 1)) }]).collect();
            let regions = thin_wall_regions(&curves, 0.5 * len, 0.0).unwrap();
            let mid = o + u * (len * f64::from(n) * 0.5);
            let left = Vec2::new(-u.y, u.x) * (0.25 * len);
            assert!(regions.iter().any(|r| r.contains(mid + left)), "{far} mm away, {n} lines: the wall is not on the left");
            assert!(!regions.iter().any(|r| r.contains(mid - left)), "{far} mm away, {n} lines: the wall is on the right");
        }
    }
}

#[test]
fn a_circle_makes_an_exact_ring() {
    let circle = Loop2::circle(Vec2::new(3.0, 4.0), 10.0).segs;
    let regions = thin_wall_regions(std::slice::from_ref(&circle), 1.0, 1.0).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 1);
    assert!(regions[0].outer.segs.iter().chain(&regions[0].holes[0].segs).all(|s| matches!(s, Seg2::Arc { .. })));
    close(area(std::slice::from_ref(&circle), 1.0, 1.0), PI * (11.0f64.det_powi(2) - 9.0f64.det_powi(2)));
    close(area(std::slice::from_ref(&circle), 3.0, 0.0), PI * (100.0 - 49.0));
    // A clockwise circle still has its inside inside.
    let cw: Vec<Seg2> = circle.iter().rev().map(Seg2::reversed).collect();
    close(area(&[cw], 3.0, 0.0), PI * (100.0 - 49.0));
}

/// A wall that reaches the centre of a circle fills it, wherever the circle starts: the point its area is told by is
/// the centre itself, which lies in no direction from it (#36512).
#[test]
fn a_wall_thicker_than_a_circle_fills_it() {
    for (center, r, start) in
        [(Vec2::ZERO, 1.0, 0.0), (Vec2::new(3.0, 5.0), 0.15, 0.0), (Vec2::new(-7.25, 5.0), 2.5, 1.0), (Vec2::new(0.0, 4.0), 0.4, -2.0)]
    {
        for sweep in [TAU, -TAU] {
            let circle = [vec![Seg2::Arc { center, radius: r, start, sweep }]];
            for inside in [1.05 * r, 1.5 * r, 4.0 * r] {
                let regions = thin_wall_regions(&circle, inside, 0.0).unwrap_or_else(|e| panic!("{center:?} {r} {start} {sweep} {inside}: {e}"));
                assert_eq!((regions.len(), regions[0].holes.len()), (1, 0));
                close(area(&circle, inside, 0.0), PI * r * r);
            }
        }
    }
}

#[test]
fn walls_that_cross_or_meet_are_one_region() {
    // Two lines crossing, and four meeting at a point: a plus of four 10 mm arms either way.
    let crossing = vec![line([-10.0, 0.0], [10.0, 0.0]), line([0.0, -10.0], [0.0, 10.0])];
    let meeting: Vec<Vec<Seg2>> = [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]].iter().map(|p| line([0.0, 0.0], *p)).collect();
    for curves in [crossing, meeting] {
        let regions = thin_wall_regions(&curves, 1.0, 1.0).unwrap();
        assert_eq!(regions.len(), 1);
        close(regions[0].area(), 4.0 * 10.0 * 2.0 - 4.0);
    }
    // A ring with a bar across it.
    let mut ring = vec![Loop2::circle(Vec2::ZERO, 10.0).segs];
    ring.push(line([-10.0, 0.0], [10.0, 0.0]));
    let regions = thin_wall_regions(&ring, 1.0, 1.0).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 2);
}

#[test]
fn separate_walls_stay_separate() {
    let regions = thin_wall_regions(&[line([0.0, 0.0], [10.0, 0.0]), line([0.0, 5.0], [10.0, 5.0])], 1.0, 1.0).unwrap();
    assert_eq!(regions.len(), 2);
}

#[test]
fn a_spline_wall_is_its_length_times_its_thickness() {
    // A gentle cubic; its wall's area is its length times the thickness (a centred wall's
    // sides are as much longer on one side as shorter on the other).
    let s = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 8.0), p2: Vec2::new(20.0, -8.0), p3: Vec2::new(30.0, 0.0) };
    // Within the fit's 1e-4 mm along both sides.
    let a = area(&[vec![s]], 0.5, 0.5);
    assert!((a - s.length()).abs() < 2.0 * s.length() * 1e-4, "{a} vs {}", s.length());
    let regions = thin_wall_regions(&[vec![s]], 0.5, 0.5).unwrap();
    for q in [0.25, 0.5, 0.75] {
        let p = s.point_at(q);
        let n = s.derivative(q).normalized().unwrap().perp();
        assert!(regions[0].contains(p + n * 0.4) && regions[0].contains(p - n * 0.4));
        assert!(!regions[0].contains(p + n * 0.6) && !regions[0].contains(p - n * 0.6));
    }
}

/// #7333: a wall as thick as the radius of an arc it follows, or thicker, on its inner side.
#[test]
fn a_wall_thicker_than_an_arcs_radius_covers_the_arcs_whole_sector() {
    let r: f64 = 2.0;
    // A line, a quarter arc of radius 2 and a line: the wall follows them on both sides.
    let path = vec![
        line([-10.0, 0.0], [0.0, 0.0]),
        vec![Seg2::Arc { center: Vec2::new(0.0, 2.0), radius: r, start: -PI / 2.0, sweep: PI / 2.0 }],
        line([2.0, 2.0], [2.0, 12.0]),
    ];
    for half in [1.9, 2.0, 2.1, 3.0] {
        let regions = thin_wall_regions(&path, half, half).unwrap_or_else(|e| panic!("wall of {} mm: {e}", 2.0 * half));
        assert_eq!(regions.len(), 1, "{} mm", 2.0 * half);
        assert!(regions[0].holes.is_empty(), "{} mm", 2.0 * half);
    }
    // The bands of a half-circle: the sector out to radius + the outer wall, however thick the inner one.
    let arc = vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: PI }];
    close(area(std::slice::from_ref(&arc), 3.0, 0.0), 0.5 * PI * r * r);
    close(area(std::slice::from_ref(&arc), 2.5, 2.5), 0.5 * PI * 4.5f64.det_powi(2));
}

#[test]
fn walls_thicker_than_a_free_form_curve_bends_or_without_thickness_are_refused() {
    let arc = vec![Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: 0.0, sweep: PI }];
    // (a wall thicker than an arc's radius is no longer refused, see below)
    assert!(thin_wall_regions(&[arc], 0.0, 3.0).is_ok());
    let l = [line([0.0, 0.0], [10.0, 0.0])];
    for (a, b) in [(0.0, 0.0), (-1.0, 2.0), (f64::NAN, 1.0), (1.0, f64::INFINITY)] {
        assert!(thin_wall_regions(&l, a, b).is_err());
    }
    assert!(thin_wall_regions(&[], 1.0, 1.0).is_err());
    assert!(thin_wall_regions(&[line([f64::NAN, 0.0], [1.0, 0.0])], 1.0, 1.0).is_err());
}

/// The edges of an `n` × `n` grid of hexagons of side `a` (pointy top), each edge once.
fn honeycomb(n: usize, a: f64) -> Vec<Vec<Seg2>> {
    let key = |p: Vec2| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    let w = a * 3f64.sqrt();
    for i in 0..n {
        for j in 0..n {
            let c = Vec2::new(i as f64 * w + if j % 2 == 1 { w / 2.0 } else { 0.0 }, j as f64 * 1.5 * a);
            let corners: Vec<Vec2> = (0..6).map(|k| c + Vec2::from_angle(PI / 6.0 + k as f64 * PI / 3.0) * a).collect();
            for k in 0..6 {
                let (p, q) = (corners[k], corners[(k + 1) % 6]);
                let edge = if key(p) < key(q) { (key(p), key(q)) } else { (key(q), key(p)) };
                if seen.insert(edge) {
                    out.push(vec![Seg2::Line { a: p, b: q }]);
                }
            }
        }
    }
    out
}

#[test]
fn a_honeycomb_is_one_region_with_a_hole_per_cell() {
    let cells = honeycomb(4, 5.0);
    let regions = thin_wall_regions(&cells, 0.4, 0.4).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 16);
}

/// A closed polygon through `pts`, one line a curve.
fn polygon(pts: &[Vec2]) -> Vec<Vec<Seg2>> {
    (0..pts.len()).map(|i| vec![Seg2::Line { a: pts[i], b: pts[(i + 1) % pts.len()] }]).collect()
}

/// A polygon with every corner cut by a segment `cut` long, as far along either side.
fn chamfered(pts: &[Vec2], cut: f64) -> Vec<Vec<Seg2>> {
    let n = pts.len();
    let mut out = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        let (da, db) = ((pts[(i + n - 1) % n] - *p).normalized().unwrap(), (pts[(i + 1) % n] - *p).normalized().unwrap());
        let along = cut / 2.0 / (da.dot(db).det_acos() / 2.0).det_sin();
        out.extend([*p + da * along, *p + db * along]);
    }
    polygon(&out)
}

/// The area of a wall along the closed convex polygon `curves`, counter-clockwise, whose
/// short sides are corners of `whole` cut off: outside, the polygon grown by `outside` with a
/// mitre at every corner; inside, `whole` shrunk by `inside`, when the wall is thick enough
/// inside that the short sides' offsets are cut away.
fn chamfered_wall_area(curves: &[Vec<Seg2>], whole: &[Vec2], inside: f64, outside: f64) -> f64 {
    let grown = |curves: &[Vec<Seg2>], d: f64| {
        let area: f64 = curves.iter().flatten().map(|s| s.area_term()).sum();
        let length: f64 = curves.iter().flatten().map(|s| s.length()).sum();
        let mitres: f64 = turns(curves, true).iter().map(|a| (a / 2.0).det_tan()).sum();
        area + length * d + d * d * mitres
    };
    grown(curves, outside) - grown(&polygon(whole), -inside)
}

#[test]
fn a_sharp_corner_cut_by_a_short_segment_keeps_its_whole_wall() {
    // A 20 mm triangle whose corners are cut by a segment far shorter than the wall is thick
    // (an imported outline's chamfer). A corner cut judged one joint at a time sees two
    // corners of 120° there and lets the long sides' square ends through: with 1 µm cuts the
    // wall was three specks at the corners, with 50 µm cuts a flag stuck out of every corner.
    let whole = [v([0.0, 0.0]), v([20.0, 0.0]), v([10.0, 10.0 * 3f64.sqrt()])];
    let outline = Loop2 { segs: polygon(&whole).into_iter().flatten().collect() };
    for (cut, inside, outside) in [(1e-3, 0.4, 0.4), (0.05, 0.8, 0.0), (1e-3, 0.8, 0.0), (0.05, 0.4, 0.4)] {
        let what = format!("{cut} mm cuts, {inside} + {outside}");
        let curves = chamfered(&whole, cut);
        let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((regions.len(), regions[0].holes.len()), (1, 1), "{what}");
        close(regions[0].area(), chamfered_wall_area(&curves, &whole, inside, outside));
        // Inside the triangle the hole is its three sides moved in: nothing of the cuts.
        assert_eq!(regions[0].holes[0].segs.len(), 3, "{what}");
        for p in regions[0].holes[0].polyline(1e-3).iter() {
            assert!((distance(&polygon(&whole), *p) - inside).abs() < 1e-6, "{what}: the inner side at {p:?}");
        }
        // No flag: an inside wall stays inside the triangle, and the outer side of any wall
        // within a mitre's reach of it (a 60° turn: the thickness over cos 30°).
        for p in regions[0].outer.polyline(1e-3).iter() {
            let d = distance(&curves, *p);
            assert!(d < outside / (PI / 6.0).det_cos() + 1e-6, "{what}: the outer side is {d} mm out at {p:?}");
            assert!(outside > 0.0 || d < 1e-9, "{what}: the wall leaves the outline at {p:?}");
        }
        if outside == 0.0 {
            assert!(regions[0].area() < outline.signed_area(), "{what}");
        }
    }
    // The same with cuts of 40 to 80 nm, a wall of 0.89 mm either side (a random check's find:
    // 113.43 mm² of wall came out as 4.22 mm² of specks under the one-joint rule).
    let pts = [
        [-1.0680298214000385, 11.279372198958132],
        [-1.0681078891956477, 11.279352749965264],
        [-5.69942393790949, -12.134835729428145],
        [-5.699391966921754, -12.134862641865652],
        [12.356883898527132, -5.20050352677525],
        [12.356899192946965, -5.200446094324977],
    ]
    .map(v);
    let curves = polygon(&pts);
    // The triangle the cuts were taken from: where the long sides' lines meet.
    let meet = |a: Vec2, b: Vec2, c: Vec2, d: Vec2| a + (b - a) * ((c - a).cross(d - c) / (b - a).cross(d - c));
    let whole = [meet(pts[5], pts[0], pts[1], pts[2]), meet(pts[1], pts[2], pts[3], pts[4]), meet(pts[3], pts[4], pts[5], pts[0])];
    let t = 0.8911156732029468;
    let regions = thin_wall_regions(&curves, t, t).unwrap();
    assert_eq!((regions.len(), regions[0].holes.len()), (1, 1));
    let expected = chamfered_wall_area(&curves, &whole, t, t);
    assert!((expected - 113.43).abs() < 0.01, "{expected}");
    close(regions[0].area(), expected);
}

/// A rectangle of `w` by `h` with corners rounded at radius `r`, where every arc leaves and
/// meets its lines turned by `kink` (radians) instead of tangent: the arcs are shorter by the
/// kink at either end, and the lines join their ends.
fn kinked_rounded_rectangle(w: f64, h: f64, r: f64, kink: f64) -> Vec<Vec<Seg2>> {
    let corners = [([w - r, r], -PI / 2.0), ([w - r, h - r], 0.0), ([r, h - r], PI / 2.0), ([r, r], PI)];
    let arcs: Vec<Seg2> =
        corners.iter().map(|(c, from)| Seg2::Arc { center: v(*c), radius: r, start: from + kink, sweep: PI / 2.0 - 2.0 * kink }).collect();
    (0..4).flat_map(|k| [vec![Seg2::Line { a: arcs[(k + 3) % 4].end(), b: arcs[k].start() }], vec![arcs[k]]]).collect()
}

#[test]
fn a_rounded_rectangle_with_slightly_kinked_fillets_is_one_ring() {
    // Fillets that meet their lines at 1e-4 rad (0.006°), as an imported outline's do. The
    // union of bands builds the inside wall, and fails or leaves slits in the centred and the
    // two-sided one; a corner cut for sharp corners only splits all three into four bodies
    // along the square band ends at the kinks.
    let (w, h, r, kink) = (26.837, 37.454, 2.5388, 1e-4);
    let curves = kinked_rounded_rectangle(w, h, r, kink);
    let joints = turns(&curves, true);
    assert!(joints.iter().all(|a| (a.abs() - kink).abs() < 1e-9), "{joints:?}");
    let length: f64 = curves.iter().flatten().map(|s| s.length()).sum();
    let bends: f64 =
        curves.iter().flatten().map(|s| s.start_tangent().cross(s.end_tangent()).det_atan2(s.start_tangent().dot(s.end_tangent()))).sum();
    let corners: f64 = joints.iter().map(|a| (a / 2.0).det_tan()).sum();
    for (inside, outside) in [(0.2266, 0.0), (0.1133, 0.1133), (0.2266, 0.0199)] {
        let what = format!("{inside} + {outside}");
        let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(regions[0].holes.len(), 1, "{what}");
        sound_wall(&regions, &curves, inside + outside, 0.0, inside.max(outside) * (1.0 + kink * kink), &what);
        // Four lines and four arcs a side, and nothing at the kinks but a corner.
        assert_eq!((regions[0].outer.segs.len(), regions[0].holes[0].segs.len()), (8, 8), "{what}");
        // The band along the outline, with what its corners and bends add outside and take
        // inside (see the arrow); the union's inside wall is 27.9877 mm² (55.9754 mm³ at 2 mm).
        let expected = length * (inside + outside) + (outside * outside - inside * inside) * (corners + bends / 2.0);
        close(regions[0].area(), expected);
        if outside == 0.0 {
            assert!((regions[0].area() - 27.9877).abs() < 2e-4, "{}", regions[0].area());
        }
    }
}

/// The widest gap between the end of one segment of a loop and the start of the next.
fn widest_gap(regions: &[Region2]) -> f64 {
    let gaps = regions
        .iter()
        .flat_map(|r| r.loops())
        .flat_map(|lp| (0..lp.segs.len()).map(move |i| lp.segs[i].end().dist(lp.segs[(i + 1) % lp.segs.len()].start())));
    gaps.fold(0.0, f64::max)
}

#[test]
fn joints_too_slight_for_a_corner_leave_no_gap_in_the_outline() {
    // A joint kinked by less than 1e-6 mm over the wall's thickness gets no corner piece; the
    // two offsets' ends, up to 1e-6 mm apart, are one point all the same (the solid's profile
    // check allows loops open by 1e-6 mm and no more).
    let exact = 1e-12;
    for kink in [1e-9, 1e-7, 5e-7, 9e-7] {
        // A line into an arc.
        let arc = Seg2::Arc { center: Vec2::from_angle(PI / 2.0 + kink) * 10.0, radius: 10.0, start: -PI / 2.0 + kink, sweep: 1.0 };
        // An arc into a line, a line into a line, and an arc into an arc of another radius.
        let back = Seg2::Arc { center: v([0.0, 10.0]), radius: 10.0, start: -PI / 2.0 - 1.0, sweep: 1.0 };
        let on = Vec2::from_angle(kink);
        let second = Seg2::Arc { center: on.perp() * 4.0, radius: 4.0, start: -PI / 2.0 + kink, sweep: 1.0 };
        let open: [Vec<Vec<Seg2>>; 4] = [
            vec![line([-10.0, 0.0], [0.0, 0.0]), vec![arc]],
            vec![vec![back], vec![Seg2::Line { a: Vec2::ZERO, b: on * 10.0 }]],
            vec![line([-10.0, 0.0], [0.0, 0.0]), vec![Seg2::Line { a: Vec2::ZERO, b: on * 10.0 }]],
            vec![vec![back], vec![second]],
        ];
        for (k, curves) in open.iter().enumerate() {
            for (inside, outside) in [(0.0, 1.0), (1.0, 0.0), (0.5, 0.5), (0.2, 0.9)] {
                let what = format!("open chain {k}, {kink} rad, {inside} + {outside}");
                let regions = thin_wall_regions(curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
                // Two sides of two pieces each, and two square ends.
                assert_eq!((regions.len(), regions[0].outer.segs.len()), (1, 6), "{what}");
                let gap = widest_gap(&regions);
                assert!(gap <= exact, "{what}: the outline is open by {gap} mm");
                let length: f64 = curves.iter().flatten().map(|s| s.length()).sum();
                let bends: f64 =
                    curves.iter().flatten().map(|s| s.start_tangent().cross(s.end_tangent()).det_atan2(s.start_tangent().dot(s.end_tangent()))).sum();
                let expected = length * (inside + outside) + (outside * outside - inside * inside) * bends / 2.0;
                assert!((regions[0].area() - expected).abs() < 1e-5, "{what}: {} mm², not {expected}", regions[0].area());
            }
        }
        // A rounded rectangle: eight such joints round a closed chain.
        let curves = kinked_rounded_rectangle(20.0, 10.0, 2.0, kink);
        for (inside, outside) in [(0.0, 1.0), (1.0, 0.0), (0.5, 0.5)] {
            let what = format!("rounded rectangle, {kink} rad, {inside} + {outside}");
            let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((regions.len(), regions[0].holes.len()), (1, 1), "{what}");
            assert_eq!((regions[0].outer.segs.len(), regions[0].holes[0].segs.len()), (8, 8), "{what}");
            let gap = widest_gap(&regions);
            assert!(gap <= exact, "{what}: the outline is open by {gap} mm");
        }
    }
}

/// A closed chain round the circle of radius 10 about the origin: a quarter arc from (0, -10)
/// to (10, 0), a half circle on to (-10, 0) whose radius is `off` smaller (so its ends are
/// `off` from its neighbours', and the vertex tolerance joins them), and six cubics back round
/// the third quadrant, each after the first leaving its joint turned by `kink` degrees, one
/// way and then the other.
fn arcs_into_kinked_cubics(off: f64, kink: f64) -> Vec<Vec<Seg2>> {
    let r = 10.0;
    let mut chain = vec![
        Seg2::Arc { center: Vec2::ZERO, radius: r, start: -PI / 2.0, sweep: PI / 2.0 },
        Seg2::Arc { center: Vec2::ZERO, radius: r - off, start: 0.0, sweep: PI },
    ];
    let step = PI / 12.0;
    let handle = r * 4.0 / 3.0 * (step / 4.0).det_tan();
    for i in 0..6 {
        let (a0, a1) = (PI + i as f64 * step, PI + (i + 1) as f64 * step);
        let turn = match i {
            0 => 0.0,
            _ if i % 2 == 1 => kink.to_radians(),
            _ => -kink.to_radians(),
        };
        let (p0, p3) = (Vec2::from_angle(a0) * r, Vec2::from_angle(a1) * r);
        let (out, into) = (Vec2::from_angle(a0 + PI / 2.0 + turn), Vec2::from_angle(a1 + PI / 2.0));
        let start = if i == 0 { Vec2::from_angle(a0) * (r - off) } else { p0 };
        chain.push(Seg2::Cubic { p0: start, p1: p0 + out * handle, p2: p3 - into * handle, p3 });
    }
    vec![chain]
}

#[test]
fn arcs_whose_ends_are_a_hair_apart_keep_their_wall_whole_and_exact() {
    // Review 2 of #15246: a joint where two arcs' ends are up to 1e-6 mm apart counts as
    // tangent, and the second arc is turned to start where the first ends. Keeping its radius,
    // a half circle (whose chord is a diameter) could not be turned at all: the whole chain
    // went back to the union of bands, slivers and all. Or it was turned with its centre moved
    // by 1e-4 mm for ends 1e-9 mm apart, and the wall's area was off by 0.002 mm².
    for (kink, inside, outside) in [(0.5, 0.0, 0.8), (0.5, 0.4, 0.4), (0.02, 0.0, 0.8)] {
        let what = format!("half circle 1e-7 mm off, kinks of {kink}°, {inside} + {outside}");
        let curves = arcs_into_kinked_cubics(1e-7, kink);
        let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((regions.len(), regions[0].holes.len()), (1, 1), "{what}");
        let far = inside.max(outside) / (kink.to_radians() / 2.0).det_cos();
        sound_wall(&regions, &curves, inside + outside, 0.0, far, &what);
        // The sides that are offsets close exactly; the side that is the curves themselves is
        // as open as they are.
        let offsets = [(&regions[0].outer, outside), (&regions[0].holes[0], inside)];
        for (side, _) in offsets.iter().filter(|(_, t)| *t > 0.0) {
            let n = side.segs.len();
            let gap = (0..n).map(|i| side.segs[i].end().dist(side.segs[(i + 1) % n].start())).fold(0.0, f64::max);
            assert!(gap <= 1e-12, "{what}: the outline is open by {gap} mm");
        }
        // The same wall as with the half circle's ends on its neighbours', but for the half
        // circle being 1e-7 mm smaller.
        let whole = area(&arcs_into_kinked_cubics(0.0, kink), inside, outside);
        assert!((regions[0].area() - whole).abs() < 1e-5, "{what}: {} mm², not {whole}", regions[0].area());
    }
    // A circle of radius 10 as two half circles, the second smaller by `off`.
    for off in [1e-9, 1e-8, 1e-7, 9e-7] {
        let curves = vec![vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0 - off, start: PI, sweep: PI },
        ]];
        for (inside, outside) in [(1.0, 0.0), (0.5, 0.5), (0.0, 1.0)] {
            let what = format!("two half circles {off} mm apart, {inside} + {outside}");
            let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((regions.len(), regions[0].holes.len()), (1, 1), "{what}");
            assert_eq!((regions[0].outer.segs.len(), regions[0].holes[0].segs.len()), (2, 2), "{what}");
            if inside > 0.0 && outside > 0.0 {
                let gap = widest_gap(&regions);
                assert!(gap <= 1e-12, "{what}: the outline is open by {gap} mm");
            }
            // Each half circle's half of a ring: within the fit tolerance along both sides, and
            // as near as an exact circle's ring is (arcs need no fit).
            let half = |r: f64| PI / 2.0 * ((r + outside).det_powi(2) - (r - inside).det_powi(2));
            let expected = half(10.0) + half(10.0 - off);
            let length = 2.0 * PI * (10.0 + outside) + 2.0 * PI * (10.0 - inside);
            assert!((regions[0].area() - expected).abs() < length * 1e-4, "{what}: {} mm², not {expected}", regions[0].area());
            close(regions[0].area(), expected);
        }
    }
}

#[test]
fn a_chain_far_from_the_origin_gets_the_wall_it_gets_near_it() {
    // The first review's random case 01047: three arcs end to end, the first two tangent (their
    // ends 2e-11 mm apart), the last two kinked by 4e-4 rad. Where the inner side is cut at the
    // kink, what the cut takes away is a sliver of 1e-14 mm²; 1e5 mm from the origin, summed
    // about the origin, its area came out as 2e-6 mm² of rounding, and the side was refused.
    let arcs = |at: Vec2| {
        vec![vec![
            Seg2::Arc { center: at + v([0.0, 6.86770749382]), radius: 6.867707493810349, start: -PI / 2.0, sweep: 1.8276404161779332 },
            Seg2::Arc {
                center: at + v([5.35313224417, 8.27368154783]),
                radius: 1.333017993567737,
                start: 0.25684408938303654,
                sweep: 0.499158527618886,
            },
            Seg2::Arc {
                center: at + v([5.44087547035, 8.35573364276]),
                radius: 1.2128882629998334,
                start: 0.7564096432108918,
                sweep: 1.1442290389303746,
            },
        ]]
    };
    let (inside, outside) = (0.05122559924362529, 0.08709485627801528);
    let near = thin_wall_regions(&arcs(Vec2::ZERO), inside, outside).unwrap();
    for at in [Vec2::ZERO, v([1e5, 1e5]), v([-7e4, 3e4])] {
        let what = format!("at {at:?}");
        let curves = arcs(at);
        let regions = thin_wall_regions(&curves, inside, outside).unwrap_or_else(|e| panic!("{what}: {e}"));
        // Three arcs a side and two square ends.
        assert_eq!((regions.len(), regions[0].outer.segs.len()), (1, 8), "{what}");
        // The same outline: moved back to the origin (where its area can be summed exactly),
        // it covers what the wall near the origin covers.
        let back = |s: &Seg2| match *s {
            Seg2::Line { a, b } => Seg2::Line { a: a - at, b: b - at },
            Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center - at, radius, start, sweep },
            _ => panic!("{what}: a {s:?}"),
        };
        let moved = Region2 { outer: Loop2 { segs: regions[0].outer.segs.iter().map(back).collect() }, holes: Vec::new() };
        assert!((moved.area() - near[0].area()).abs() < 1e-9, "{what}: {} mm², not {}", moved.area(), near[0].area());
    }
}

#[test]
fn walls_come_in_the_order_the_union_alone_gives_them() {
    // One sketch with walls that meet (a circle with a bar across it: the union builds those)
    // and walls that stand alone (built from their own sides). The bodies of one extrude are
    // named in this order, so it must not depend on how each wall was built: here the circle
    // with the bar, listed first, is first.
    let ring = |c: [f64; 2], r: f64| Loop2::circle(v(c), r).segs;
    let rect = |x: f64| {
        vec![line([x, -5.0], [x + 20.0, -5.0]), line([x + 20.0, -5.0], [x + 20.0, 5.0]), line([x + 20.0, 5.0], [x, 5.0]), line([x, 5.0], [x, -5.0])]
    };
    let mut curves = vec![ring([0.0, 0.0], 20.0), line([-20.0, 0.0], [20.0, 0.0]), ring([60.0, 0.0], 5.0)];
    curves.extend(rect(-60.0));
    let regions = thin_wall_regions(&curves, 0.5, 0.5).unwrap();
    assert_eq!(regions.iter().map(|r| r.holes.len()).collect::<Vec<_>>(), [2, 1, 1]);
    close(regions[1].area(), PI * (5.5f64.det_powi(2) - 4.5f64.det_powi(2)));
    close(regions[2].area(), 60.0);
    // The same and other mixes, however the curves are listed: region for region what the
    // union alone gives (compared by area and by a point inside).
    let bar = line([-20.0, 0.0], [20.0, 0.0]);
    let cross = line([100.0, -8.0], [100.0, 8.0]);
    let mixes: Vec<Vec<Vec<Seg2>>> = vec![
        curves.clone(),
        curves.iter().rev().cloned().collect(),
        // Alone, together, alone.
        [vec![ring([60.0, 0.0], 5.0)], vec![ring([0.0, 0.0], 20.0), bar.clone()], rect(-60.0)].concat(),
        // The bar listed before everything, its circle after everything.
        [vec![bar.clone(), ring([60.0, 0.0], 5.0)], rect(-60.0), vec![ring([0.0, 0.0], 20.0)]].concat(),
        // Two groups for the union with a wall alone between and after them, and an open wall.
        [
            vec![ring([0.0, 0.0], 20.0), bar.clone()],
            rect(-60.0),
            vec![ring([100.0, 0.0], 6.0), cross.clone(), ring([60.0, 0.0], 5.0), line([-60.0, 20.0], [-40.0, 25.0])],
        ]
        .concat(),
        // Rings whose walls overlap (the union's) round a ring alone, and one outside.
        vec![ring([0.0, 0.0], 3.0), ring([0.0, 0.0], 10.0), ring([60.0, 0.0], 5.0), ring([0.0, 0.0], 10.6)],
    ];
    // A curve in the lens of two overlapping rings, whose outside walls it touches: it is
    // walked before every ring (open chains first), but no part of it is on the outline of the
    // region the three make, so that region stands where its rings do: after the ring alone.
    let lens = Seg2::Cubic { p0: v([40.36, 4.28]), p1: v([41.88, 2.98]), p2: v([43.40, 1.90]), p3: v([44.93, 3.30]) };
    let in_lens = vec![ring([41.44, 32.99], 8.15), vec![lens], ring([32.59, 4.01], 9.96), ring([48.09, 1.92], 7.53)];
    let regions = thin_wall_regions(&in_lens, 0.0, 0.561).unwrap();
    assert_eq!(regions.len(), 2);
    assert!(regions[0].contains(v([41.44, 32.99 + 8.4])), "the ring alone is first");
    let mixes: Vec<(Vec<Vec<Seg2>>, f64, f64)> = mixes.into_iter().map(|curves| (curves, 0.5, 0.5)).chain([(in_lens, 0.0, 0.561)]).collect();
    for (k, (curves, inside, outside)) in mixes.iter().enumerate() {
        let regions = thin_wall_regions(curves, *inside, *outside).unwrap();
        let union = crate::thin::union_only_regions(curves, *inside, *outside).unwrap();
        assert_eq!(regions.len(), union.len(), "mix {k}");
        assert!(regions.len() >= 2, "mix {k}");
        for (at, (mine, theirs)) in regions.iter().zip(&union).enumerate() {
            assert!((mine.area() - theirs.area()).abs() < 1e-6 && mine.contains(theirs.interior_point()), "mix {k}: region {at} is another wall");
        }
    }
}

/// Only a closed chain that no other curve meets is told as one (a tapered Thin Extrude leans
/// both of its sides the same way, #7016): a circle and a rectangle are; an open arc, and a
/// rectangle with a line across it (walls the union builds), are not.
#[test]
fn only_a_closed_chain_alone_is_told_as_a_closed_wall() {
    let flags = |curves: &[Vec<Seg2>]| -> Vec<bool> {
        crate::thin_wall_regions_closed(curves, 1.0, 1.0).unwrap_or_else(|e| panic!("wall: {e}")).into_iter().map(|(_, closed)| closed).collect()
    };
    let circle = [0.0, PI].map(|start| vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start, sweep: PI }]);
    assert_eq!(flags(&circle), [true]);
    assert_eq!(flags(&rectangle()), [true]);
    assert_eq!(flags(&[vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: PI }]]), [false]);
    let mut divided = rectangle();
    divided.push(line([20.0, 0.0], [20.0, 20.0]));
    assert!(flags(&divided).iter().all(|closed| !closed), "{:?}", flags(&divided));
    // Two closed chains apart are each one; the regions are the ones `thin_wall_regions` gives.
    let mut two = rectangle();
    two.extend([0.0, PI].map(|start| vec![Seg2::Arc { center: Vec2::new(100.0, 0.0), radius: 20.0, start, sweep: PI }]));
    assert_eq!(flags(&two), [true, true]);
    let plain = thin_wall_regions(&two, 1.0, 1.0).unwrap();
    let marked = crate::thin_wall_regions_closed(&two, 1.0, 1.0).unwrap();
    assert_eq!(plain.len(), marked.len());
    for (a, (b, _)) in plain.iter().zip(&marked) {
        close(a.area(), b.area());
    }
}

/// The profile of a wall with these ends and corners.
fn shaped(curves: &[Vec<Seg2>], inside: f64, outside: f64, ends: WallEnds, corners: WallCorners) -> WallProfile {
    thin_wall_profile(curves, &WallShape { inside, outside, ends, corners }).unwrap_or_else(|e| panic!("wall: {e}"))
}

fn covered(wall: &WallProfile) -> f64 {
    wall.regions.iter().map(|(r, _)| r.area()).sum()
}

/// #36496's example: a centred wall 4 wide along a line 30 long. Its round ends are half circles
/// of radius 2 about the line's ends, so it spans 34 and covers 30 x 4 and one whole circle.
#[test]
fn round_ends_reach_half_the_thickness_past_an_open_wall() {
    let l = [line([0.0, 0.0], [30.0, 0.0])];
    let wall = shaped(&l, 2.0, 2.0, WallEnds::Round, WallCorners::Mitre);
    assert_eq!(wall.regions.len(), 1);
    let (region, closed) = &wall.regions[0];
    assert!(!closed && region.holes.is_empty());
    let b = region.outer.segs.iter().fold(solidcraft_geom::Aabb2::default(), |b, s| b.union(&s.bounds()));
    for (got, want) in [(b.min.x, -2.0), (b.max.x, 32.0), (b.min.y, -2.0), (b.max.y, 2.0)] {
        close(got, want);
    }
    let radii: Vec<f64> = region.outer.segs.iter().filter_map(|s| if let Seg2::Arc { radius, .. } = s { Some(*radius) } else { None }).collect();
    assert_eq!((region.outer.segs.len(), radii), (4, vec![2.0, 2.0]));
    close(covered(&wall), 120.0 + 4.0 * PI);
    // On one side of the line only, the end is still a half circle over the whole thickness.
    close(covered(&shaped(&l, 4.0, 0.0, WallEnds::Round, WallCorners::Mitre)), 120.0 + 4.0 * PI);
    // A quarter circle of radius 10, 2 thick: (11^2 - 9^2) pi / 4, and a circle of radius 1.
    let arc = [vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI / 2.0 }]];
    close(covered(&shaped(&arc, 1.0, 1.0, WallEnds::Round, WallCorners::Mitre)), 11.0 * PI);
}

/// The ends and the corners are chosen apart: a wall 4 wide along an L of 30 and 20. Mitred it
/// covers 50 x 4 (the corner's inner overlap is the mitre's square); a round corner puts a quarter
/// circle of radius 2 in the place of the 2 x 2 square outside it; round ends add a circle.
#[test]
fn the_corner_of_an_open_wall_rounds_without_changing_its_ends() {
    let l = [line([0.0, 0.0], [30.0, 0.0]), line([30.0, 20.0], [30.0, 0.0])];
    for ends in [WallEnds::Square, WallEnds::Round] {
        let added = if ends == WallEnds::Round { 4.0 * PI } else { 0.0 };
        let mitred = shaped(&l, 2.0, 2.0, ends, WallCorners::Mitre);
        let rounded = shaped(&l, 2.0, 2.0, ends, WallCorners::Round);
        close(covered(&mitred), 200.0 + added);
        close(covered(&rounded), 196.0 + PI + added);
        assert_eq!((mitred.regions[0].0.outer.segs.len(), rounded.regions[0].0.outer.segs.len()), (6, 7));
        // Both ends are the very same pieces.
        for end in [Vec2::new(0.0, 0.0), Vec2::new(30.0, 20.0)] {
            let at = |wall: &WallProfile| -> Vec<Seg2> {
                let near = |s: &&Seg2| s.start().lerp(s.end(), 0.5).dist(end) < 1e-9;
                wall.regions[0].0.outer.segs.iter().filter(near).copied().collect()
            };
            assert_eq!(at(&mitred).len(), 1);
            assert_eq!(at(&mitred), at(&rounded));
        }
        let corner = rounded.rounds.iter().find(|r| !r.end).unwrap();
        assert_eq!((corner.at, rounded.rounds.len()), (Vec2::new(30.0, 0.0), if ends == WallEnds::Round { 3 } else { 1 }));
        assert!(matches!(corner.arc, Seg2::Arc { radius, .. } if radius == 2.0));
        assert_eq!(rounded.regions[0].0.outer.segs.iter().filter(|s| rounded.round_of(s).is_some()).count(), rounded.rounds.len());
    }
    // The round is about the corner: where the wall's outer side lies on the curves it stays
    // sharp (2 x 48), and on the outside alone it has the whole thickness for its radius.
    close(covered(&shaped(&l, 2.0, 0.0, WallEnds::Square, WallCorners::Round)), 96.0);
    close(covered(&shaped(&l, 0.0, 2.0, WallEnds::Square, WallCorners::Round)), 100.0 + PI);
}

/// A closed path has no free ends: round ones give the very wall square ones give. Its outer
/// corners round, its inner side stays sharp; a corner turning in rounds on the inner side.
#[test]
fn a_closed_wall_has_corners_but_no_ends() {
    let square = shaped(&rectangle(), 1.0, 1.0, WallEnds::Square, WallCorners::Mitre);
    let round = shaped(&rectangle(), 1.0, 1.0, WallEnds::Round, WallCorners::Mitre);
    assert_eq!(round.regions, square.regions);
    assert!(round.rounds.is_empty());
    let corners = shaped(&rectangle(), 1.0, 1.0, WallEnds::Round, WallCorners::Round);
    assert!(corners.regions[0].1 && corners.rounds.iter().all(|r| !r.end));
    assert_eq!((corners.regions[0].0.outer.segs.len(), corners.regions[0].0.holes[0].segs.len()), (8, 4));
    // Each of the four 1 x 1 corner squares becomes a quarter circle.
    close(covered(&corners), 42.0 * 22.0 - 38.0 * 18.0 - 4.0 + PI);
    let l = polygon(&[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [20.0, 20.0], [20.0, 40.0], [0.0, 40.0]].map(|[x, y]| Vec2::new(x, y)));
    let [mitred, rounded] = [WallCorners::Mitre, WallCorners::Round].map(|c| shaped(&l, 1.0, 1.0, WallEnds::Square, c));
    close(covered(&mitred) - covered(&rounded), 6.0 * (1.0 - PI / 4.0));
    assert_eq!((rounded.regions[0].0.outer.segs.len(), rounded.regions[0].0.holes[0].segs.len()), (11, 7));
}

/// Two lines 40 long that turn back at 10 degrees, 2 thick: past the mitre limit the corner is
/// cut off, but its round is still the arc of 170 degrees and radius 1. The two walls overlap on
/// the inner side in a kite of area cot 5 deg.
#[test]
fn a_corner_too_sharp_to_mitre_still_rounds() {
    let a = 10f64.to_radians();
    let v = [line([40.0, 0.0], [0.0, 0.0]), line([0.0, 0.0], [40.0 * a.det_cos(), 40.0 * a.det_sin()])];
    let wall = shaped(&v, 1.0, 1.0, WallEnds::Square, WallCorners::Round);
    close(covered(&wall), 160.0 - 1.0 / (a / 2.0).det_tan() + (PI - a) / 2.0);
}

/// Walls that cross or meet are built as a union: their free ends and corners round too.
#[test]
fn walls_that_cross_or_meet_have_round_ends_and_corners() {
    // Two lines 20 long crossing, 2 thick: 40 + 40 - 4, and four half circles of radius 1.
    let cross = [line([-10.0, 0.0], [10.0, 0.0]), line([0.0, -10.0], [0.0, 10.0])];
    let wall = shaped(&cross, 1.0, 1.0, WallEnds::Round, WallCorners::Mitre);
    assert_eq!((wall.regions.len(), wall.rounds.len()), (1, 4));
    close(covered(&wall), 76.0 + 2.0 * PI);
    assert_eq!(wall.regions[0].0.outer.segs.iter().filter(|s| wall.round_of(s).is_some_and(|r| r.end)).count(), 4);
    // Three lines from one point, at 0, 45 and 90 degrees: the wall turns 90 degrees on the far
    // side. 1 thick on both sides, its 1 x 1 square there becomes a quarter circle. With 2 inside
    // and 1 outside it is 2 x 1, one side reaching further than the other: the arc tangent to
    // both has radius 1 and takes the same corner off it.
    let fan = [line([0.0, 0.0], [20.0, 0.0]), line([0.0, 0.0], [15.0, 15.0]), line([0.0, 0.0], [0.0, 20.0])];
    for (inside, outside) in [(1.0, 1.0), (2.0, 1.0)] {
        let [mitred, rounded] = [WallCorners::Mitre, WallCorners::Round].map(|c| shaped(&fan, inside, outside, WallEnds::Square, c));
        assert_eq!((mitred.regions.len(), rounded.regions.len()), (1, 1));
        close(covered(&mitred) - covered(&rounded), 1.0 - PI / 4.0);
    }
}

/// The box around a wall's outlines: least x and y, greatest x and y.
fn reach(wall: &WallProfile) -> [f64; 4] {
    let segs = wall.regions.iter().flat_map(|(r, _)| &r.outer.segs);
    let b = segs.fold(solidcraft_geom::Aabb2::default(), |b, s| b.union(&s.bounds()));
    [b.min.x, b.min.y, b.max.x, b.max.y]
}

/// #36496 review: a T whose stem, 25 long, starts in the middle of a bar 40 long. The stem's start
/// is no free end, so it stays straight and nothing reaches past the bar's far side; the other
/// three ends are round, half circles of radius 2. The wall is 4 wide, `inside` of it above the bar
/// and left of the stem: it covers the bar, the stem past the bar's upper side and three half
/// circles.
#[test]
fn the_stem_of_a_t_has_no_round_end_on_the_bar() {
    let tee = [line([-20.0, 0.0], [20.0, 0.0]), line([0.0, 0.0], [0.0, 25.0])];
    for (inside, outside) in [(4.0, 0.0), (3.0, 1.0), (1.0, 3.0), (0.0, 4.0)] {
        let wall = shaped(&tee, inside, outside, WallEnds::Round, WallCorners::Mitre);
        assert_eq!((wall.regions.len(), wall.rounds.len()), (1, 3), "{inside} {outside}");
        for (got, want) in reach(&wall).into_iter().zip([-22.0, -outside, 22.0, 27.0]) {
            close(got, want);
        }
        close(covered(&wall), 160.0 + 4.0 * (25.0 - inside) + 6.0 * PI);
        let mut free: Vec<[f64; 2]> = wall.rounds.iter().map(|r| [r.at.x, r.at.y]).collect();
        free.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(free, [[-20.0, 0.0], [0.0, 25.0], [20.0, 0.0]]);
    }
}

/// The same with a stem that ends on an arc: the upper half of a circle of radius 20, the wall 3
/// inside and 1 outside it (radii 17 to 21), and a line from its top down to (0, -5), 1 to its left
/// and 3 to its right. Nothing reaches past radius 21. The wall covers half the ring, the stem below
/// radius 17 (x from -1 to 3) and three half circles of radius 2.
#[test]
fn a_stem_that_ends_on_an_arc_has_no_round_end_there() {
    let curves = [vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: PI }], line([0.0, 20.0], [0.0, -5.0])];
    let wall = shaped(&curves, 3.0, 1.0, WallEnds::Round, WallCorners::Mitre);
    assert_eq!((wall.regions.len(), wall.rounds.len()), (1, 3));
    for (got, want) in reach(&wall).into_iter().zip([-21.0, -7.0, 21.0, 21.0]) {
        close(got, want);
    }
    let under = |x: f64| 0.5 * (x * (17.0 * 17.0 - x * x).sqrt() + 17.0 * 17.0 * (x / 17.0).det_asin());
    close(covered(&wall), 76.0 * PI + 20.0 + under(3.0) - under(-1.0) + 6.0 * PI);
}

/// Where a stem's straight end would touch the bar in one point, its round stays and joins them: a
/// stem out from the top of an arc whose wall lies inside it, and one that slants off a line whose
/// wall lies below it. The round, 2 deep, does not reach through the 4 of the bar.
#[test]
fn a_stem_that_would_hang_on_a_point_keeps_its_round() {
    let arc = [vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: PI }], line([0.0, 20.0], [0.0, 45.0])];
    let slant = [line([20.0, 0.0], [-20.0, 0.0]), line([0.0, 0.0], [20.0, 20.0])];
    for (curves, bottom) in [(&arc, -2.0), (&slant, -4.0)] {
        assert_eq!(shaped(curves, 4.0, 0.0, WallEnds::Square, WallCorners::Mitre).regions.len(), 2);
        let wall = shaped(curves, 4.0, 0.0, WallEnds::Round, WallCorners::Mitre);
        assert_eq!((wall.regions.len(), wall.rounds.len()), (1, 4));
        close(reach(&wall)[1], bottom);
    }
}

/// Nearly a whole circle of radius 10, 2 thick, its ends 1.5 apart: square ends leave it open,
/// round ones of radius 1 meet, and the wall closes into a ring.
#[test]
fn round_ends_that_run_into_each_other_join() {
    let gap = 2.0 * (1.5f64 / 20.0).det_asin();
    let arc = [vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: gap / 2.0, sweep: 2.0 * PI - gap }]];
    let holes = |ends| {
        let wall = shaped(&arc, 1.0, 1.0, ends, WallCorners::Mitre);
        assert_eq!(wall.regions.len(), 1);
        wall.regions[0].0.holes.len()
    };
    assert_eq!((holes(WallEnds::Square), holes(WallEnds::Round)), (0, 1));
}

/// A kink so slight that its round would be under a micrometre long keeps its mitre, and no
/// joint of a rounded wall leaves a gap in its outline.
#[test]
fn slight_kinks_make_no_sliver_rounds() {
    for (turn, pieces) in [(1e-4f64, 6), (0.2, 7)] {
        let k = [line([0.0, 0.0], [20.0, 0.0]), line([20.0, 0.0], [20.0 + 20.0 * turn.det_cos(), 20.0 * turn.det_sin()])];
        let wall = shaped(&k, 1.0, 1.0, WallEnds::Square, WallCorners::Round);
        assert_eq!(wall.regions[0].0.outer.segs.len(), pieces, "{turn}");
        let regions: Vec<Region2> = wall.regions.into_iter().map(|(r, _)| r).collect();
        assert!(widest_gap(&regions) < 1e-9);
    }
}

/// Kept along its chain, a wall's `left` is the chain's left whichever way the chain bends, where
/// [`thin_wall_regions`] turns the chain to bend left; the thickness, area and shape are the same.
#[test]
fn a_wall_along_its_chain_keeps_its_side_when_the_bend_turns() {
    for y in [12.0, 10.0, 8.0] {
        let bent = vec![line([0.0, 10.0], [20.0, 10.0]), line([20.0, 10.0], [40.0, y])];
        let left = crate::thin_wall_regions_along(&bent, 2.0, 0.0).unwrap();
        let right = crate::thin_wall_regions_along(&bent, 0.0, 2.0).unwrap();
        assert_eq!((left.len(), right.len()), (1, 1));
        let (above, below) = (Vec2::new(10.0, 11.0), Vec2::new(10.0, 9.0));
        assert!(left[0].contains(above) && !left[0].contains(below), "y = {y}");
        assert!(right[0].contains(below) && !right[0].contains(above), "y = {y}");
        // Turned to bend left, the inside is above only where the chain bends up.
        let inside = thin_wall_regions(&bent, 2.0, 0.0).unwrap();
        assert_eq!(inside[0].contains(above), y >= 10.0, "y = {y}");
        // Both walls together are the wall 2 to each side.
        let both: f64 = thin_wall_regions(&bent, 2.0, 2.0).unwrap().iter().map(|r| r.area()).sum();
        close(left[0].area() + right[0].area(), both);
    }
}

/// The two sides of a one-sided spline wall are two walls: the piece on the curve itself counts as
/// the side without thickness, not as whichever side rounding puts it on.
#[test]
fn a_one_sided_spline_walls_two_sides_are_told_apart() {
    let s = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 8.0), p2: Vec2::new(20.0, -8.0), p3: Vec2::new(30.0, 0.0) };
    let curves = [vec![s]];
    for (left, right) in [(1.0, 0.0), (0.0, 1.0)] {
        let regions = crate::thin_wall_regions_along(&curves, left, right).unwrap();
        assert_eq!(regions.len(), 1);
        let owners = crate::offset_owners_along(&curves, &regions[0], left, right);
        let mut sides = [0, 0];
        for (seg, owner) in owners.iter().filter(|(seg, _)| !matches!(seg, Seg2::Line { .. })) {
            let on_curve = distance(&curves, seg.point_at(0.5)) < 1e-3;
            assert_eq!(*owner, Some((0, (left > right) != on_curve)), "{left} left, {right} right: {seg:?}");
            sides[usize::from(on_curve)] += 1;
        }
        assert!(sides[0] > 0 && sides[1] > 0, "{sides:?}");
    }
}

/// #8649: the boxes a wall's regions close to. A ring in a ring closes the space between them and
/// leaves its own open; a third ring in there is a box of its own; an open wall inside stands in
/// the room, one beside goes round nothing.
#[test]
fn walls_close_to_boxes_by_what_stands_in_what() {
    let ring = |r: f64| [0.0, PI].map(|start| vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start, sweep: PI }]);
    let disk = |r: f64| PI * r * r;
    let boxes = |curves: &[Vec<Seg2>]| crate::closable_walls(&thin_wall_regions(curves, 1.0, 1.0).unwrap());
    let areas = |curves: &[Vec<Seg2>]| {
        let mut all: Vec<(f64, Vec<f64>)> = boxes(curves).iter().map(|w| (w.filled.area(), w.rooms.iter().map(|r| r.area()).collect())).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        all
    };
    let mut curves = ring(30.0).to_vec();
    curves.extend(ring(20.0));
    let two = areas(&curves);
    assert_eq!(two.len(), 1);
    close(two[0].0, disk(31.0) - disk(19.0));
    assert_eq!(two[0].1.len(), 1);
    close(two[0].1[0], disk(29.0) - disk(21.0));
    curves.extend(ring(10.0));
    let three = areas(&curves);
    assert_eq!(three.len(), 2);
    close(three[1].0, disk(11.0));
    close(three[1].1[0], disk(9.0));
    // Two rooms, a wall in one of them and a wall beside.
    let mut rooms = rectangle();
    rooms.extend([line([20.0, 0.0], [20.0, 20.0]), line([5.0, 10.0], [15.0, 10.0]), line([60.0, 0.0], [60.0, 20.0])]);
    let walls = areas(&rooms);
    assert_eq!(walls.len(), 2);
    close(walls[0].0, 42.0 * 22.0);
    close(walls[0].1.iter().sum(), 2.0 * 18.0 * 18.0 - 20.0);
    close(walls[1].0, 40.0);
    assert!(walls[1].1.is_empty());
}
