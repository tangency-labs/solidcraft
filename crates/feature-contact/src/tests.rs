//! Outlines against values worked out by hand, and against the solids' intersection.
use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::{Loop2, Vec2};
use solidcraft_kernel::{BoolOp, boolean, extrude_planar_regions, face_surface, measure_mass, transform_matrix};

use super::*;
use crate::segments::{area, box_gap, distance, inside};

type Mat = [[f64; 4]; 4];
/// Outlines further apart than this are settled by their distance.
const TOUCH: f64 = 1e-4;
const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn shift(x: f64, y: f64, z: f64) -> Mat {
    turned(Vec3::new(x, y, z), 0.0, 0.0)
}

/// Every way `body` is a stack of prisms with outlines of lines and arcs (or held between two such, for
/// walls swept from splines), those of fewest layers first. None for a body that is not a flat part.
pub(crate) fn outlines(body: &Body) -> Vec<Outline> {
    let directions = Directions::of(body);
    Part { body, directions: &directions }.outlines().count();
    directions.into_read()
}

/// Turned by `roll` about x, then by `turn` about z, then moved by `by`.
fn turned(by: Vec3, roll: f64, turn: f64) -> Mat {
    let ((s, c), (sr, cr)) = (turn.det_sin_cos(), roll.det_sin_cos());
    [[c, s, 0.0, 0.0], [-s * cr, c * cr, sr, 0.0], [s * sr, -c * sr, cr, 0.0], [by.x, by.y, by.z, 1.0]]
}

/// A repeatable run of numbers in 0..1.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn point(&mut self) -> Vec2 {
        Vec2::new(10.0 * self.next(), 10.0 * self.next())
    }
    fn seg(&mut self) -> Seg2 {
        if self.next() < 0.4 {
            return Seg2::Line { a: self.point(), b: self.point() };
        }
        let sweep = if self.next() < 0.2 { TAU } else { (self.next() - 0.5) * 2.0 * TAU };
        Seg2::Arc { center: self.point(), radius: 0.2 + 4.0 * self.next(), start: 7.0 * self.next(), sweep }
    }
}

fn cut(s: &Seg2, n: usize) -> Vec<Vec2> {
    match *s {
        Seg2::Arc { .. } => (0..=n).map(|i| s.point_at(i as f64 / n as f64)).collect(),
        _ => vec![s.start(), s.end()],
    }
}

#[test]
fn segment_distances_match_finely_cut_arcs() {
    let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
    let pairs: Vec<(Seg2, Seg2)> = (0..60).map(|_| (numbers.seg(), numbers.seg())).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(8).min(pairs.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let aabb_dist = |a_min: Vec2, a_max: Vec2, b_min: Vec2, b_max: Vec2| -> f64 {
        let dx = (a_min.x - b_max.x).max(b_min.x - a_max.x).max(0.0);
        let dy = (a_min.y - b_max.y).max(b_min.y - a_max.y).max(0.0);
        dx.det_hypot(dy)
    };
    let chunk_boxes = |pts: &[Vec2], chunk: usize| -> Vec<(usize, usize, Vec2, Vec2)> {
        let segs = pts.len().saturating_sub(1);
        let mut out = Vec::with_capacity(segs.div_ceil(chunk));
        let mut start = 0;
        while start < segs {
            let end = (start + chunk).min(segs);
            let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
            let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for p in &pts[start..=end] {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            out.push((start, end, lo, hi));
            start = end;
        }
        out
    };
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let pairs = &pairs;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(s, t)) = pairs.get(idx) else { break };
                            let (p, q) = (cut(&s, 600), cut(&t, 600));
                            let (pb, qb) = (chunk_boxes(&p, 24), chunk_boxes(&q, 24));
                            let mut least = f64::INFINITY;
                            for &(ps, pe, p_lo, p_hi) in &pb {
                                for &(qs, qe, q_lo, q_hi) in &qb {
                                    if aabb_dist(p_lo, p_hi, q_lo, q_hi) >= least {
                                        continue;
                                    }
                                    for a in p[ps..=pe].windows(2) {
                                        let (ax_lo, ax_hi) = (a[0].x.min(a[1].x), a[0].x.max(a[1].x));
                                        let (ay_lo, ay_hi) = (a[0].y.min(a[1].y), a[0].y.max(a[1].y));
                                        if aabb_dist(Vec2::new(ax_lo, ay_lo), Vec2::new(ax_hi, ay_hi), q_lo, q_hi) >= least {
                                            continue;
                                        }
                                        let x = Seg2::Line { a: a[0], b: a[1] };
                                        for b in q[qs..=qe].windows(2) {
                                            let y = Seg2::Line { a: b[0], b: b[1] };
                                            least = least.min(distance(&x, &y));
                                            if least == 0.0 {
                                                break;
                                            }
                                        }
                                        if least == 0.0 {
                                            break;
                                        }
                                    }
                                    if least == 0.0 {
                                        break;
                                    }
                                }
                                if least == 0.0 {
                                    break;
                                }
                            }
                            let d = distance(&s, &t);
                            // A chord of 1/600 of a turn is at most 6e-5 mm off a 4.2 mm arc; a crossing is 0 in both.
                            assert!((d - least).abs() < 2e-4, "{d} {least} {s:?} {t:?}");
                            assert!((d - distance(&t, &s)).abs() < 1e-12);
                            assert!(box_gap(&s.bounds(), &t.bounds()) <= d + 1e-12);
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

fn boxed(loops: &[Loop2]) -> Vec<Boxed> {
    loops.iter().flat_map(|l| &l.segs).map(|s| (*s, s.bounds())).collect()
}

/// A slot (two lines, two half turns) with a round hole, the points asked level with its corners,
/// its centres and the hole, where a ray cast would graze.
#[test]
fn inside_a_slot_with_a_hole() {
    let v = Vec2::new;
    let slot = Loop2 {
        segs: vec![
            Seg2::Line { a: v(0.0, -2.0), b: v(10.0, -2.0) },
            Seg2::Arc { center: v(10.0, 0.0), radius: 2.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: v(10.0, 2.0), b: v(0.0, 2.0) },
            Seg2::Arc { center: v(0.0, 0.0), radius: 2.0, start: FRAC_PI_2, sweep: PI },
        ],
    };
    assert!((area(&slot) - (40.0 + 4.0 * PI)).abs() < 1e-12);
    assert!((area(&slot.reversed()) + 40.0 + 4.0 * PI).abs() < 1e-12);
    let hole = Loop2::circle(v(5.0, 0.0), 1.0).reversed();
    for (loops, over) in [([slot.clone(), hole.clone()], false), ([slot.reversed(), hole.reversed()], true)] {
        let segs = boxed(&loops);
        for (p, want) in [
            (v(0.0, 0.0), true),
            (v(-1.5, 0.0), true),
            (v(11.9, 0.0), true),
            (v(5.0, 0.0), false),
            (v(5.0, 1.5), true),
            (v(3.0, 0.0), true),
            (v(-3.0, 0.0), false),
            (v(-3.0, 2.0), false),
            (v(-3.0, -2.0), false),
            (v(-1.9, 1.9), false),
            (v(11.9, -1.9), false),
            (v(13.0, 0.0), false),
        ] {
            assert_eq!(inside(p, &segs), want, "{p:?} turned over: {over}");
        }
    }
}

/// A plate with its caps at z = `lo` and `hi`.
fn plate(outer: Loop2, holes: Vec<Loop2>, lo: f64, hi: f64) -> Body {
    extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes }], lo, hi).unwrap()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Loop2 {
    let v = Vec2::new;
    Loop2::polygon(&[v(x, y), v(x + w, y), v(x + w, y + h), v(x, y + h)])
}

/// What the outlines make of `b`, placed by `at`, against `a` where it is: asked both ways round.
fn outlines_say(a: &Body, b: &Body, at: &Mat) -> bool {
    let (oa, ob) = (outlines(a), outlines(b));
    let found = [(&oa, &IDENTITY, &ob, at), (&ob, at, &oa, &IDENTITY)]
        .map(|(x, fx, y, fy)| !FlatPair::of_outlines(x, fx, y, fy).expect("both flat").overlap(TOUCH).expect("decided").is_empty());
    assert_eq!(found[0], found[1], "the other way round");
    found[0]
}

/// The volume the solids share; `None`: undecided.
fn shared_volume(a: &Body, b: &Body, at: &Mat) -> Option<f64> {
    match boolean(a, &transform_matrix(b, *at).unwrap(), BoolOp::Intersect) {
        Err(_) => None,
        Ok(None) => Some(0.0),
        Ok(Some(shared)) => Some(measure_mass(&shared).unwrap().volume),
    }
}

/// What the outlines make of it, which the solids have to agree with where they can tell.
fn both_say(a: &Body, b: &Body, at: &Mat) -> bool {
    let hit = outlines_say(a, b, at);
    if let Some(volume) = shared_volume(a, b, at) {
        assert_eq!(volume > 0.0, hit, "the solids share {volume} mm3");
    }
    hit
}

/// Outlines touching, barely crossing and lying on each other: which side of a boundary the material
/// is on, for a bar 10 x 4 and a disc of radius 2.
#[test]
fn crossing_outlines_share_area_and_touching_ones_do_not() {
    let v = Vec2::new;
    let layer = |outer: Loop2, holes: Vec<Loop2>, by: Vec2| {
        let moved = |l: &Loop2| Loop2 { segs: l.segs.iter().map(|s| s.mapped(|p| p + by, solidcraft_math::ArcMap::turn(0.0, false))).collect() };
        Layer::new(0.0, 1.0, vec![Region2 { outer: moved(&outer), holes: holes.iter().map(moved).collect() }])
    };
    let bar = |by: Vec2| layer(rect(0.0, 0.0, 10.0, 4.0), Vec::new(), by);
    let disc = |by: Vec2| layer(Loop2::circle(Vec2::ZERO, 2.0), Vec::new(), by);
    let says = |a: &Layer, b: &Layer| {
        let found = pair::overlap(a, b, TOUCH).expect("decided");
        assert_eq!(pair::overlap(b, a, TOUCH), Some(found), "the other way round");
        found
    };
    for (by, want) in [
        // Flush along a side, whole and in part, and corner to corner.
        (v(10.0, 0.0), false),
        (v(10.0, 1.0), false),
        (v(3.0, 4.0), false),
        (v(10.0, 4.0), false),
        // The same place, and slid along itself, where boundaries run together on the same side.
        (v(0.0, 0.0), true),
        (v(3.0, 0.0), true),
        (v(9.999, 0.0), true),
        (v(9.999_95, 1.0), true),
        // Less deep than the kernel's intersections see is touching.
        (v(9.999_999, 1.0), false),
        // Nearly the same place, every boundary within that depth of the other.
        (v(1e-6, 1e-5), true),
        (v(10.000_001, 1.0), false),
    ] {
        assert_eq!(says(&bar(Vec2::ZERO), &bar(by)), want, "bar moved by {by:?}");
    }
    for depth in [3e-5, 1e-4, 1e-3, 0.1, 1.0, 2.0] {
        // Into a side, out of it, and into a corner.
        assert!(says(&bar(Vec2::ZERO), &disc(v(5.0, -2.0 + depth))), "{depth}");
        assert!(!says(&bar(Vec2::ZERO), &disc(v(5.0, -2.0 - depth))), "{depth}");
        let k = std::f64::consts::FRAC_1_SQRT_2 * (2.0 - depth);
        assert!(says(&bar(Vec2::ZERO), &disc(v(-k, -k))), "{depth}");
    }
    for depth in [0.0, 1e-9, 1e-6, 1e-5] {
        assert!(!says(&bar(Vec2::ZERO), &disc(v(5.0, -2.0 + depth))), "{depth}");
    }
    // A pin in its hole: touching the wall, into it, and filling it.
    let plate = layer(rect(0.0, 0.0, 10.0, 4.0), vec![Loop2::circle(v(5.0, 2.0), 1.0).reversed()], Vec2::ZERO);
    let pin = |radius: f64, x: f64| layer(Loop2::circle(v(5.0, 2.0), radius), Vec::new(), v(x, 0.0));
    assert!(!says(&plate, &pin(0.9, 0.1)) && says(&plate, &pin(0.9, 0.1001)) && !says(&plate, &pin(1.0, 0.0)));
}

/// A pin turning in a bore of its own radius fills it and overlaps nothing; 0.01 mm more does.
#[test]
fn a_pin_turns_in_a_bore_of_its_radius() {
    let c = Vec2::new(0.0, 0.0);
    let bored = plate(rect(-20.0, -20.0, 40.0, 40.0), vec![Loop2::circle(c, 5.0)], 0.0, 10.0);
    for (radius, hit) in [(5.0, false), (5.01, true), (4.99, false)] {
        let pin = plate(Loop2::circle(c, radius), Vec::new(), -5.0, 15.0);
        for k in 0..36 {
            let at = turned(Vec3::ZERO, 0.0, f64::from(k) * 0.177);
            assert_eq!(outlines_say(&bored, &pin, &at), hit, "radius {radius} turn {k}");
        }
    }
    assert!(both_say(&bored, &plate(Loop2::circle(c, 5.01), Vec::new(), -5.0, 15.0), &IDENTITY));
}

#[test]
fn plates_edge_to_edge_touch_until_pushed_into_each_other() {
    let (a, b) = (plate(rect(0.0, 0.0, 30.0, 20.0), Vec::new(), 0.0, 5.0), plate(rect(30.0, 0.0, 30.0, 20.0), Vec::new(), 0.0, 5.0));
    for (x, y, hit) in
        [(0.0, 0.0, false), (0.0, 7.0, false), (0.0, 20.0, false), (0.01, 0.0, false), (-0.01, 0.0, true), (-0.01, 7.0, true), (-0.01, 20.0, false)]
    {
        assert_eq!(outlines_say(&a, &b, &shift(x, y, 0.0)), hit, "{x} {y}");
    }
    assert!(both_say(&a, &b, &shift(-0.01, 7.0, 0.0)));
    // On top of each other: caps touching, and 0.01 mm into each other.
    for (z, hit) in [(5.0, false), (5.0 - 1e-9, false), (5.0 - 1e-5, false), (4.99, true), (-5.0, false), (-4.99, true)] {
        assert_eq!(outlines_say(&a, &b, &shift(-20.0, 3.0, z)), hit, "z {z}");
    }
}

/// A disc against a straight edge, against another disc, and inside a round hole, at tangency, just
/// clear of it and just past it.
#[test]
fn tangent_outlines_touch() {
    let v = Vec2::new;
    let disc = plate(Loop2::circle(v(0.0, 0.0), 3.0), Vec::new(), 0.0, 5.0);
    let edge = plate(rect(-20.0, -10.0, 40.0, 10.0), Vec::new(), 0.0, 5.0);
    let round = plate(Loop2::circle(v(0.0, 0.0), 7.0), Vec::new(), 0.0, 5.0);
    let hole = plate(rect(-20.0, -20.0, 40.0, 40.0), vec![Loop2::circle(v(0.0, 0.0), 8.0)], 0.0, 5.0);
    let (c, s) = (0.6, 0.8);
    for past in [-1e-3, 0.0, 1e-3] {
        let hit = past > 0.0;
        let up = 3.0 - past;
        assert_eq!(outlines_say(&edge, &disc, &shift(4.3, up, 0.0)), hit, "edge {past}");
        let out = 10.0 - past;
        assert_eq!(outlines_say(&round, &disc, &shift(c * out, s * out, 0.0)), hit, "outside {past}");
        let within = 5.0 + past;
        assert_eq!(outlines_say(&hole, &disc, &shift(c * within, s * within, 0.0)), hit, "inside {past}");
    }
}

#[test]
fn a_part_in_a_hole_is_clear_and_in_material_is_not() {
    let block = plate(rect(0.0, 0.0, 60.0, 30.0), vec![rect(5.0, 5.0, 20.0, 20.0)], 0.0, 10.0);
    let small = plate(rect(0.0, 0.0, 4.0, 4.0), Vec::new(), 2.0, 8.0);
    for (x, y, hit) in [(12.0, 12.0, false), (40.0, 12.0, true), (70.0, 12.0, false)] {
        let at = shift(x, y, 0.0);
        assert_eq!(both_say(&block, &small, &at), hit, "{x}");
    }
}

/// An L with a rounded end against the same part turned over, at placements all round it.
#[test]
fn a_part_turned_over_is_decided_as_its_solid() {
    let v = Vec2::new;
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: v(0.0, 0.0), b: v(30.0, 0.0) },
            Seg2::Arc { center: v(30.0, 4.0), radius: 4.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: v(30.0, 8.0), b: v(8.0, 8.0) },
            Seg2::Line { a: v(8.0, 8.0), b: v(8.0, 25.0) },
            Seg2::Line { a: v(8.0, 25.0), b: v(0.0, 25.0) },
            Seg2::Line { a: v(0.0, 25.0), b: v(0.0, 0.0) },
        ],
    };
    let part = plate(outer, vec![Loop2::circle(v(29.0, 4.0), 2.5)], 0.0, 6.0);
    let mut seen = [0, 0];
    for i in 0..9 {
        for j in 0..7 {
            let by = Vec3::new(-41.3 + 10.7 * f64::from(i), -33.1 + 11.9 * f64::from(j), 5.0);
            // Over about x, then turned a little in its plane.
            seen[usize::from(both_say(&part, &part, &turned(by, PI, 0.37 * f64::from(i))))] += 1;
        }
    }
    assert!(seen[0] > 5 && seen[1] > 5, "{seen:?}");
}

/// A cap in two faces: the outline is read whole, without the edge between them, and decides alike.
#[test]
fn a_cap_split_into_two_faces_is_read_whole() {
    let whole = plate(rect(0.0, 0.0, 40.0, 20.0), vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)], 0.0, 5.0);
    let cap = (0..whole.face_count())
        .find(|f| matches!(face_surface(&whole, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z > 0.5))
        .unwrap();
    let cut = Plane { origin: Vec3::new(25.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let split = solidcraft_kernel::split_faces(&whole, &[cap], &solidcraft_kernel::SplitTool::Plane(cut)).unwrap();
    assert_eq!(split.face_count(), whole.face_count() + 1);
    let read = outlines(&split);
    let along_z = |o: &&Outline| parallel(o.plane.normal(), Vec3::Z);
    for o in read.iter().filter(along_z) {
        let covered: f64 = o.layers[0].regions.iter().flat_map(Region2::loops).map(area).sum();
        assert!((covered - (800.0 - 16.0 * PI)).abs() < 1e-6, "{covered}");
    }
    assert_eq!(read.iter().filter(along_z).map(|o| o.layers[0].regions.len()).collect::<Vec<_>>(), [1]);
    let small = plate(rect(0.0, 0.0, 4.0, 4.0), Vec::new(), 0.0, 5.0);
    for (x, y, hit) in
        [(8.0, 8.0, false), (23.0, 8.0, true), (30.0, 8.0, true), (39.0, 8.0, true), (40.0, 8.0, false), (41.0, 8.0, false), (23.0, -4.0, false)]
    {
        assert_eq!(outlines_say(&split, &small, &shift(x, y, 0.0)), hit, "{x} {y}");
    }
}

#[test]
fn a_part_tilted_out_of_the_plane_is_not_decided_on_outlines() {
    let round = || Loop2::circle(Vec2::new(0.0, 0.0), 5.0);
    let (a, b) = (outlines(&plate(round(), Vec::new(), 0.0, 5.0)), outlines(&plate(round(), Vec::new(), 0.0, 5.0)));
    let pair = |angle: f64| FlatPair::of_outlines(&a, &IDENTITY, &b, &turned(Vec3::ZERO, angle, 0.0)).is_some();
    assert!(pair(0.0) && pair(PI));
    assert!(!pair(1e-6) && !pair(-1e-6) && !pair(PI + 1e-6) && !pair(1.0));
}

fn less(b: &Body, tool: &Body) -> Body {
    boolean(b, tool, BoolOp::Cut).unwrap().unwrap()
}

fn joined(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

fn round(x: f64, y: f64, r: f64, lo: f64, hi: f64) -> Body {
    plate(Loop2::circle(Vec2::new(x, y), r), Vec::new(), lo, hi)
}

/// The layers read along z: their levels and the area of their sections, from the top down.
fn layers_along_z(b: &Body) -> Vec<(f64, f64, f64)> {
    let read = outlines(b);
    let o = read.iter().find(|o| parallel(o.plane.normal(), Vec3::Z)).expect("flat along z");
    let covered = |l: &Layer| l.regions.iter().flat_map(Region2::loops).map(area).sum::<f64>();
    let up = o.plane.normal().z > 0.0;
    let mut out: Vec<_> = o.layers.iter().map(|l| if up { (l.lo, l.hi, covered(l)) } else { (-l.hi, -l.lo, covered(l)) }).collect();
    out.sort_by(|x, y| y.0.total_cmp(&x.0));
    out
}

/// The area of the least there is of each layer read along z, from the top down: `None` where no hole
/// passes it across.
fn least_along_z(b: &Body) -> Vec<Option<f64>> {
    let read = outlines(b);
    let o = read.iter().find(|o| parallel(o.plane.normal(), Vec3::Z)).expect("flat along z");
    let covered = |l: &Layer| l.regions.iter().flat_map(Region2::loops).map(area).sum::<f64>();
    let up = o.plane.normal().z > 0.0;
    let mut out: Vec<_> = o.layers.iter().map(|l| (if up { l.lo } else { -l.hi }, l.least.as_deref().map(covered))).collect();
    out.sort_by(|x, y| y.0.total_cmp(&x.0));
    out.into_iter().map(|(_, least)| least).collect()
}

fn assert_least(b: &Body, want: &[Option<f64>]) {
    let got = least_along_z(b);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.is_some() == w.is_some() && g.zip(*w).is_none_or(|(g, w)| (g - w).abs() < 1e-6), "{got:?} {want:?}");
    }
}

/// A rod of radius `r` along y, from y = -40 to 40, its axis at `x` and `z`: a hole across a part when
/// cut from it.
fn across_y(x: f64, z: f64, r: f64) -> Body {
    solidcraft_kernel::cylinder(Vec3::new(x, -40.0, z), Vec3::Y, r, 80.0).unwrap()
}

fn assert_layers(b: &Body, want: &[(f64, f64, f64)]) {
    let got = layers_along_z(b);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9 && (g.2 - w.2).abs() < 1e-6, "{got:?} {want:?}");
    }
}

#[test]
fn a_stepped_part_is_read_as_layers() {
    let block = || plate(rect(0.0, 0.0, 30.0, 20.0), Vec::new(), 0.0, 10.0);
    assert_eq!(outlines(&block()).len(), 3, "a box is a prism three ways");
    assert_layers(&block(), &[(0.0, 10.0, 600.0)]);
    // A blind pocket, from the top and from below.
    let pocket = less(&block(), &plate(rect(10.0, 5.0, 10.0, 10.0), Vec::new(), 6.0, 12.0));
    assert_layers(&pocket, &[(6.0, 10.0, 500.0), (0.0, 6.0, 600.0)]);
    let below = less(&block(), &plate(rect(10.0, 5.0, 10.0, 10.0), Vec::new(), -2.0, 4.0));
    assert_layers(&below, &[(4.0, 10.0, 600.0), (0.0, 4.0, 500.0)]);
    // A counterbored hole.
    let bored = less(&less(&block(), &round(15.0, 10.0, 3.0, -2.0, 12.0)), &round(15.0, 10.0, 6.0, 7.0, 12.0));
    assert_layers(&bored, &[(7.0, 10.0, 600.0 - 36.0 * PI), (0.0, 7.0, 600.0 - 9.0 * PI)]);
    // Forty walls that face forty ways: an area of 40 r^2 / 2 sin(2 pi / 40).
    let many: Vec<Vec2> = (0..40).map(|k| Vec2::from_angle(TAU * f64::from(k) / 40.0) * 10.0).collect();
    assert_layers(&plate(Loop2::polygon(&many), Vec::new(), 0.0, 5.0), &[(0.0, 5.0, 2000.0 * (TAU / 40.0).det_sin())]);
    // A closed cavity.
    let hollow = less(&block(), &round(15.0, 10.0, 4.0, 3.0, 8.0));
    assert_layers(&hollow, &[(8.0, 10.0, 600.0), (3.0, 8.0, 600.0 - 16.0 * PI), (0.0, 3.0, 600.0)]);
    // A boss flush with two sides, and one within.
    let boss = joined(&joined(&block(), &plate(rect(0.0, 0.0, 8.0, 8.0), Vec::new(), 10.0, 14.0)), &round(20.0, 10.0, 5.0, 10.0, 16.0));
    assert_layers(&boss, &[(14.0, 16.0, 25.0 * PI), (10.0, 14.0, 25.0 * PI + 64.0), (0.0, 10.0, 600.0)]);
    // A shouldered pin.
    let pin = joined(&round(0.0, 0.0, 3.0, -5.0, 12.0), &round(0.0, 0.0, 6.0, 12.0, 18.0));
    assert_layers(&pin, &[(12.0, 18.0, 36.0 * PI), (-5.0, 12.0, 9.0 * PI)]);
    // A hole across it: the shank where it passes, as if it were not there, and less its band.
    let across = less(&pin, &across_y(0.0, 0.0, 1.0));
    assert_layers(&across, &[(12.0, 18.0, 36.0 * PI), (1.0, 12.0, 9.0 * PI), (-1.0, 1.0, 9.0 * PI), (-5.0, -1.0, 9.0 * PI)]);
    let band = 2.0 * (8_f64.sqrt() + 9.0 * (1.0_f64 / 3.0).det_asin());
    assert_least(&across, &[None, None, Some(9.0 * PI - band), None]);
    // A countersink: a cone is no wall.
    let plane = Plane { origin: Vec3::new(15.0, 10.0, 0.0), x: Vec3::X, y: Vec3::Z };
    let v = Vec2::new;
    let cone = Region2 { outer: Loop2::polygon(&[v(0.0, 7.0), v(5.0, 12.0), v(0.0, 12.0)]), holes: Vec::new() };
    let cone = solidcraft_kernel::revolve(&plane, &[cone], v(0.0, 0.0), v(0.0, 1.0), TAU).unwrap();
    assert!(outlines(&less(&block(), &cone[0])).is_empty());
}

/// A pin of radius 5 from z = 5.5 to 10.5 against the edge of a block 16 high, with blind holes of
/// radius 2 and 7 drilled 10 deep into that edge, their axes at z = 8. Where the pin's caps are, 2.5
/// from the axes, the small hole is not there and the large one is 2 sqrt(42.75) wide, wider than the
/// pin: the pin goes into it as far as that, and the outlines tell how far it is from the rim, the
/// walls and the bottom, for a move that keeps its levels.
#[test]
fn a_pin_goes_into_a_hole_across_an_edge_as_far_as_the_hole_is_wide_at_its_caps() {
    let drill = |x: f64, r: f64| solidcraft_kernel::cylinder(Vec3::new(x, 64.0, 8.0), Vec3::Y, r, 11.0).unwrap();
    let block = less(&less(&plate(rect(0.0, 65.0, 80.0, 20.0), Vec::new(), 0.0, 16.0), &drill(25.0, 2.0)), &drill(55.0, 7.0));
    let pin = round(0.0, 0.0, 5.0, 5.5, 10.5);
    let rim = 55.0 - 42.75_f64.sqrt();
    let (ob, op) = (outlines(&block), outlines(&pin));
    for (x, y, want) in [
        // Beside the rim on the edge, and beside the small hole.
        (48.0, 59.9, Some(0.1)),
        (25.0, 59.9, Some(0.1)),
        (25.0, 60.2, None),
        // Into the large hole, clear of its rim, then into it.
        (53.4, 62.0, Some((53.4 - rim).det_hypot(3.0) - 5.0)),
        (52.0, 62.0, None),
        // Down to its bottom, between its walls.
        (55.0, 69.5, Some(0.5)),
        (55.0, 70.2, None),
    ] {
        let at = shift(x, y, 0.0);
        assert_eq!(both_say(&block, &pin, &at), want.is_none(), "{x} {y}");
        let Some(want) = want else { continue };
        for gap in [FlatPair::of_outlines(&ob, &IDENTITY, &op, &at), FlatPair::of_outlines(&op, &at, &ob, &IDENTITY)]
            .map(|p| p.unwrap().gap(&MetLayers::default(), true))
        {
            assert!(gap.is_some_and(|g| (g - want).abs() < 1e-9), "{x} {y}: {gap:?} {want}");
        }
    }
}

/// A pin with a head in a counterbored hole: 0.1 mm of room round the shank and 0.2 mm round the
/// head, which rests on the shoulder at z = 12.
#[test]
fn a_shouldered_pin_in_a_counterbored_hole() {
    let base = plate(rect(-20.0, -20.0, 40.0, 40.0), Vec::new(), 0.0, 20.0);
    let plate = less(&less(&base, &round(0.0, 0.0, 3.0, -2.0, 22.0)), &round(0.0, 0.0, 6.0, 12.0, 22.0));
    let pin = |shank: f64, head: f64| joined(&round(0.0, 0.0, shank, -5.0, 12.0), &round(0.0, 0.0, head, 12.0, 18.0));
    let fits = pin(2.9, 5.8);
    for (x, y, z, hit) in [
        (0.0, 0.0, 0.0, false),
        (0.0, 0.0, 1e-9, false),
        (0.0, 0.0, -1e-9, false),
        (0.05, 0.05, 0.0, false),
        // The shank into the wall of the hole, its head still clear.
        (0.11, 0.0, 0.5, true),
        (0.09, 0.0, 0.5, false),
        // The head past the shoulder.
        (0.0, 0.0, -0.01, true),
        // Lifted until the shank is out of the hole: only the head's room counts, then none.
        (0.15, 0.0, 17.5, false),
        (0.21, 0.0, 5.0, true),
        (9.0, 0.0, 30.0, false),
    ] {
        assert_eq!(both_say(&plate, &fits, &shift(x, y, z)), hit, "{x} {y} {z}");
    }
    assert!(both_say(&plate, &pin(2.9, 6.01), &shift(0.0, 0.0, 1.0)));
    assert!(both_say(&plate, &pin(3.01, 5.8), &shift(0.0, 0.0, 1.0)));
    // Turning where it sits, the other way up, and from below.
    for k in 0..12 {
        let turned = turned(Vec3::new(0.05, 0.0, 0.0), 0.0, 0.53 * f64::from(k));
        assert!(!both_say(&plate, &fits, &turned), "{k}");
    }
    let over = |z: f64| turned(Vec3::new(0.0, 0.0, z), PI, 0.0);
    // Its head, from -18 to -12, under the plate, the shank up through the hole.
    assert!(!both_say(&plate, &fits, &over(12.0)));
    assert!(both_say(&plate, &fits, &over(12.01)));
    // How far it is from the shoulder, from the wall, and from the layer the move leads into.
    let (op, of) = (outlines(&plate), outlines(&fits));
    let pair = |at: &Mat| FlatPair::of_outlines(&op, &IDENTITY, &of, at).unwrap().gap(&MetLayers::default(), false).unwrap();
    assert!((pair(&shift(0.0, 0.0, 0.03)) - 0.03).abs() < 1e-9);
    assert!((pair(&shift(0.0, 0.0, 2.0)) - 0.1).abs() < 1e-9);
    let resting = FlatPair::of_outlines(&op, &IDENTITY, &of, &IDENTITY).unwrap();
    assert!(resting.gap(&MetLayers::default(), false).unwrap() < 1e-9);
    let aside = FlatPair::of_outlines(&op, &IDENTITY, &of, &shift(0.15, 0.0, 0.0)).unwrap().overlap(TOUCH).unwrap();
    assert!(!aside.is_empty() && (resting.gap(&aside, false).unwrap() - 0.1).abs() < 1e-9, "{aside:?}");
}

/// A square boss, 10 wide, in a square pocket with 0.1 mm of room each side, turning: its corners
/// reach 5 (cos t + sin t) along each wall's normal, 5.1 at 1.16 degrees.
#[test]
fn a_boss_turns_in_a_pocket_until_its_corners_meet_the_walls() {
    let low = joined(&plate(rect(-20.0, -20.0, 40.0, 40.0), Vec::new(), 0.0, 10.0), &plate(rect(-5.0, -5.0, 10.0, 10.0), Vec::new(), 10.0, 14.0));
    let high = less(&plate(rect(-15.0, -15.0, 30.0, 30.0), Vec::new(), 10.0, 20.0), &plate(rect(-5.1, -5.1, 10.2, 10.2), Vec::new(), 9.0, 14.5));
    for (degrees, hit) in
        [(0.0, false), (1.0, false), (-1.0, false), (1.3, true), (-1.3, true), (45.0, true), (89.0, false), (90.0, false), (181.0, false)]
    {
        let at = turned(Vec3::ZERO, 0.0, f64::to_radians(degrees));
        assert_eq!(both_say(&low, &high, &at), hit, "{degrees}");
    }
    for (x, z, hit) in [(0.09, 0.0, false), (0.11, 0.0, true), (0.0, -0.01, true), (0.0, 0.3, false), (3.0, 3.9, true), (3.0, 4.1, false)] {
        assert_eq!(both_say(&low, &high, &shift(x, 0.0, z)), hit, "{x} {z}");
    }
}

/// Plates on each other, one far inside the other's outline, with their caps a rounding error apart
/// or into each other: there is no room between them, however far it is to the edge.
#[test]
fn parts_resting_on_each_other_have_no_gap() {
    let (a, b) = (
        outlines(&plate(rect(0.0, 0.0, 100.0, 100.0), Vec::new(), 0.0, 10.0)),
        outlines(&plate(rect(40.0, 40.0, 20.0, 20.0), Vec::new(), 0.0, 10.0)),
    );
    for off in [-1e-9, -1e-13, 0.0, 1e-13, 1e-9] {
        let gap = FlatPair::of_outlines(&a, &IDENTITY, &b, &shift(0.0, 0.0, 10.0 + off)).unwrap().gap(&MetLayers::default(), false).unwrap();
        assert!(gap <= 2e-9, "{off}: {gap}");
    }
    let gap = |x: f64, z: f64| FlatPair::of_outlines(&a, &IDENTITY, &b, &shift(x, 0.0, z)).unwrap().gap(&MetLayers::default(), false).unwrap();
    assert!((gap(0.0, 12.0) - 2.0).abs() < 1e-12);
    assert!((gap(63.0, 4.0) - 3.0).abs() < 1e-12);
    assert!((gap(63.0, 14.0) - 5.0).abs() < 1e-12);
}

/// Parts of every kind above against each other at scattered placements, either way up: wherever the
/// solids can tell, the outlines say the same. (Within the kernel's own tolerance of touching the two
/// may differ, which a scattered placement does not hit.)
#[test]
fn scattered_pairs_are_decided_as_their_solids() {
    let v = Vec2::new;
    let slot = Loop2 {
        segs: vec![
            Seg2::Line { a: v(0.0, -4.0), b: v(22.0, -4.0) },
            Seg2::Arc { center: v(22.0, 0.0), radius: 4.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: v(22.0, 4.0), b: v(0.0, 4.0) },
            Seg2::Arc { center: v(0.0, 0.0), radius: 4.0, start: FRAC_PI_2, sweep: PI },
        ],
    };
    let ell = Loop2::polygon(&[v(0.0, 0.0), v(30.0, 0.0), v(30.0, 8.0), v(8.0, 8.0), v(8.0, 25.0), v(0.0, 25.0)]);
    let block = plate(rect(-15.0, -10.0, 30.0, 20.0), Vec::new(), 0.0, 10.0);
    let parts = [
        less(&block, &plate(rect(-5.0, -5.0, 10.0, 10.0), Vec::new(), 4.0, 12.0)),
        less(&less(&block, &round(0.0, 0.0, 3.0, -2.0, 12.0)), &round(0.0, 0.0, 6.0, 7.0, 12.0)),
        joined(&block, &round(5.0, 0.0, 4.0, 10.0, 16.0)),
        joined(&round(0.0, 0.0, 3.0, -5.0, 12.0), &round(0.0, 0.0, 6.0, 12.0, 18.0)),
        plate(slot, vec![Loop2::circle(v(20.0, 0.0), 2.5)], 0.0, 6.0),
        plate(ell, vec![Loop2::circle(v(4.0, 4.0), 3.0)], 0.0, 5.0),
    ];
    let part_outlines: Vec<_> = parts.iter().map(outlines).collect();
    let mut numbers = Numbers(0x1234_5678_9ABC_DEF1);
    let mut tasks = Vec::with_capacity(210);
    for i in 0..parts.len() {
        for j in i..parts.len() {
            for k in 0..10 {
                let by = Vec3::new(44.0 * numbers.next() - 22.0, 36.0 * numbers.next() - 18.0, 30.0 * numbers.next() - 12.0);
                let at = turned(by, if k % 2 == 0 { 0.0 } else { PI }, TAU * numbers.next());
                tasks.push((i, j, at));
            }
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(8).min(tasks.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let seen = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let tasks = &tasks;
                let parts = &parts;
                let part_outlines = &part_outlines;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = [0usize; 2];
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(i, j, at)) = tasks.get(idx) else { break };
                            let (oa, ob) = (&part_outlines[i], &part_outlines[j]);
                            let found = [(oa, &IDENTITY, ob, &at), (ob, &at, oa, &IDENTITY)].map(|(x, fx, y, fy)| {
                                !FlatPair::of_outlines(x, fx, y, fy).expect("both flat").overlap(TOUCH).expect("decided").is_empty()
                            });
                            assert_eq!(found[0], found[1], "the other way round");
                            let hit = found[0];
                            assert_eq!(shared_volume(&parts[i], &parts[j], &at).map(|v| v > 0.0), Some(hit), "{at:?}");
                            local[usize::from(hit)] += 1;
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().fold([0usize; 2], |mut acc, h| {
            let l = h.join().unwrap();
            acc[0] += l[0];
            acc[1] += l[1];
            acc
        })
    });
    assert!(seen[0] > 50 && seen[1] > 50, "{seen:?}");
}

// A placement that is no rigid motion, and a body that is no solid, are left to the solids.
#[test]
fn what_is_not_rigid_or_not_solid_is_refused() {
    let part = plate(rect(0.0, 0.0, 10.0, 10.0), Vec::new(), 0.0, 5.0);
    let read = outlines(&part);
    let pair = |at: &Mat| FlatPair::of_outlines(&read, &IDENTITY, &read, at).is_some();
    assert!(pair(&IDENTITY));
    for (row, column, to) in [(0, 0, -1.0), (2, 2, 2.0), (3, 0, f64::NAN), (1, 1, f64::INFINITY)] {
        let mut at = IDENTITY;
        at[row][column] = to;
        assert!(!pair(&at), "{at:?}");
    }
    // An open box: its sections close, but it holds no material.
    let top =
        (0..part.face_count()).find(|f| matches!(face_surface(&part, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z > 0.5)).unwrap();
    assert!(outlines(&solidcraft_kernel::remove_faces(&part, &[top]).unwrap()).is_empty());
    // One rounded edge leaves a prism along that edge; two that are square to each other leave none.
    let rounded = |edges: &[Vec3]| outlines(&solidcraft_kernel::fillet(&part, edges, 1.0).unwrap()).len();
    assert_eq!(rounded(&[Vec3::new(5.0, 0.0, 5.0)]), 1);
    assert_eq!(rounded(&[Vec3::new(5.0, 0.0, 5.0), Vec3::new(0.0, 5.0, 5.0)]), 0);
}

/// The wall of a hole or a boss that the kernel's section leaves out closes nothing and opens nothing:
/// the corners and circles the body has at that level show that it is missing.
#[test]
fn a_section_without_one_of_its_loops_is_refused() {
    let base = plate(rect(0.0, 0.0, 60.0, 30.0), Vec::new(), 0.0, 10.0);
    // A round hole, a square one and, above, a round boss and a square one, where each is alone.
    let holed = less(&less(&base, &round(10.0, 15.0, 4.0, -1.0, 11.0)), &plate(rect(20.0, 10.0, 8.0, 8.0), Vec::new(), -1.0, 11.0));
    let body = joined(&joined(&holed, &round(38.0, 15.0, 5.0, 10.0, 16.0)), &plate(rect(48.0, 8.0, 9.0, 9.0), Vec::new(), 10.0, 16.0));
    assert_layers(&body, &[(10.0, 16.0, 25.0 * PI + 81.0), (0.0, 10.0, 1800.0 - 16.0 * PI - 64.0)]);
    let read = outlines(&body);
    let surfaces: Vec<_> = (0..body.face_count()).map(|f| Some(face_surface(&body, f).unwrap())).collect();
    let traces = traces(&body, &surfaces, &read[0].plane).unwrap();
    for layer in &read[0].layers {
        let level = 0.5 * (layer.lo + layer.hi);
        assert!(is_whole(layer, level, &traces));
        assert!(!is_whole(&Layer::new(layer.lo, layer.hi, Vec::new()), level, &traces), "nothing at all");
        let loops = || layer.regions.iter().flat_map(Region2::loops).cloned();
        assert!(loops().count() >= 2);
        for lost in 0..loops().count() {
            let left = loops().enumerate().filter(|(i, _)| *i != lost).map(|(_, outer)| Region2 { outer, holes: Vec::new() }).collect();
            assert!(!is_whole(&Layer::new(layer.lo, layer.hi, left), level, &traces), "without loop {lost}");
        }
    }
}

/// Walls split all round half way between the caps, where the section is taken, are read as whole ones.
#[test]
fn walls_split_where_the_section_is_taken_are_read_whole() {
    let whole = plate(rect(0.0, 0.0, 40.0, 20.0), vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)], 0.0, 5.0);
    let is_wall = |f: &usize| !matches!(face_surface(&whole, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z.abs() > 0.5);
    let walls: Vec<usize> = (0..whole.face_count()).filter(is_wall).collect();
    let half = Plane { origin: Vec3::new(0.0, 0.0, 2.5), x: Vec3::X, y: Vec3::Y };
    let split = solidcraft_kernel::split_faces(&whole, &walls, &solidcraft_kernel::SplitTool::Plane(half)).unwrap();
    assert_eq!(split.face_count(), whole.face_count() + walls.len());
    assert_layers(&split, &[(0.0, 5.0, 800.0 - 16.0 * PI)]);
    let pin = round(10.0, 10.0, 3.0, 0.0, 5.0);
    assert!(!both_say(&split, &pin, &shift(0.9, 0.0, 0.0)) && both_say(&split, &pin, &shift(1.1, 0.0, 0.0)));
}

/// An island in a hole and two lumps side by side: what is between them is clear, what is on either is
/// not, and the lump further off counts as much as the nearer one.
#[test]
fn parts_in_several_pieces_are_decided_piece_by_piece() {
    let v = Vec2::new;
    let region = |outer: Loop2, holes: Vec<Loop2>| Region2 { outer, holes };
    let ring = region(rect(0.0, 0.0, 40.0, 40.0), vec![rect(5.0, 5.0, 30.0, 30.0).reversed()]);
    let pieces =
        Layer::new(0.0, 5.0, vec![ring, region(Loop2::circle(v(20.0, 20.0), 5.0), Vec::new()), region(rect(50.0, 0.0, 10.0, 40.0), Vec::new())]);
    let say = |x: f64, y: f64, w: f64, h: f64| {
        let other = Layer::new(0.0, 5.0, vec![region(rect(x, y, w, h), Vec::new())]);
        let found = pair::overlap(&pieces, &other, TOUCH).expect("decided");
        assert_eq!(pair::overlap(&other, &pieces, TOUCH), Some(found), "the other way round");
        found
    };
    for (x, y, w, h, hit) in [
        (6.0, 6.0, 5.0, 28.0, false),
        (18.0, 18.0, 4.0, 4.0, true),
        (14.0, 14.0, 12.0, 12.0, true),
        (24.0, 19.0, 4.0, 2.0, true),
        (25.1, 19.0, 4.0, 2.0, false),
        (41.0, 0.0, 8.0, 40.0, false),
        (41.0, 0.0, 9.1, 40.0, true),
        (52.0, 10.0, 2.0, 2.0, true),
        (-5.0, -5.0, 80.0, 60.0, true),
    ] {
        assert_eq!(say(x, y, w, h), hit, "{x} {y} {w} {h}");
    }
}

/// A blade a ten-thousandth thick leaves no room to look beside its edge, so the area shared decides: a
/// hundred-thousandth into the bar is a touch, as for any part, and half its thickness is not.
#[test]
fn a_sliver_no_deeper_than_a_touch_is_no_overlap() {
    let layer = |outer: Loop2| Layer::new(0.0, 1.0, vec![Region2 { outer, holes: Vec::new() }]);
    let bar = layer(rect(0.0, 0.0, 10.0, 4.0));
    for (depth, hit) in [(0.0, false), (1e-5, false), (5e-5, true), (9e-5, true)] {
        let blade = layer(rect(0.0, 4.0 - depth, 10.0, 1e-4));
        assert_eq!(pair::overlap(&bar, &blade, TOUCH), Some(hit), "{depth}");
        assert_eq!(pair::overlap(&blade, &bar, TOUCH), Some(hit), "{depth}");
    }
}

/// Past a thousand metres a double has too few digits left for two outlines to be compared.
#[test]
fn what_is_too_far_away_or_too_large_is_refused() {
    let near = plate(rect(0.0, 0.0, 10.0, 10.0), Vec::new(), 0.0, 5.0);
    assert!(outlines(&transform_matrix(&near, shift(1.1e6, 0.0, 0.0)).unwrap()).is_empty());
    assert!(!outlines(&transform_matrix(&near, shift(0.9e6, 0.0, 0.0)).unwrap()).is_empty());
    let read = outlines(&near);
    let pair = |x: f64, z: f64| FlatPair::of_outlines(&read, &IDENTITY, &read, &shift(x, 0.0, z)).is_some();
    assert!(pair(0.9e6, 0.0) && !pair(1.1e6, 0.0) && !pair(0.0, -1.1e6) && !pair(f64::INFINITY, 0.0));
    let arc = |radius: f64| Seg2::Arc { center: Vec2::new(0.0, -radius), radius, start: FRAC_PI_2, sweep: -1e-6 };
    let usable = |s: Seg2| Layer::new(0.0, 1.0, vec![Region2 { outer: Loop2 { segs: vec![s] }, holes: Vec::new() }]).is_usable();
    assert!(usable(arc(0.9e6)) && !usable(arc(1.1e6)) && !usable(Seg2::Line { a: Vec2::ZERO, b: Vec2::new(f64::NAN, 0.0) }));
}

/// A round boss 0.00005 high on each broad face of a plate 100 m long, where a millionth of a
/// millimetre per metre of the body merges levels 0.0001 apart: a probe 0.00004 into the top boss,
/// deeper than a touch, is not taken for clear.
#[test]
fn bosses_a_hair_high_on_a_very_long_plate_are_not_lost() {
    let base = plate(rect(0.0, 0.0, 100_000.0, 20.0), Vec::new(), 0.0, 10.0);
    let body = joined(&joined(&base, &round(10.0, 10.0, 5.0, 10.0, 10.000_05)), &round(10.0, 10.0, 5.0, -0.000_05, 0.0));
    let probe = plate(rect(8.0, 8.0, 4.0, 4.0), Vec::new(), 10.000_01, 15.0);
    let (ob, op) = (outlines(&body), outlines(&probe));
    let said = FlatPair::of_outlines(&ob, &IDENTITY, &op, &IDENTITY).map(|p| p.overlap(TOUCH));
    assert!(!matches!(said, Some(Some(ref m)) if m.is_empty()), "{said:?}, levels {:?}", layers_along_z(&body));
}

/// Two discs of radius 100 m, one turned 8e-10 rad out of the other's plane (within what reads as
/// parallel) and 0.00004 above it at the centre: 100 m out, the turn takes its rim 0.00008 lower,
/// 0.00004 into the other, deeper than a touch. Not decided clear.
#[test]
fn a_turn_too_small_to_read_is_not_taken_as_none_across_a_large_outline() {
    let disc = outlines(&round(0.0, 0.0, 100_000.0, 0.0, 10.0));
    let at = turned(Vec3::new(0.0, 0.0, 10.000_04), 8e-10, 0.0);
    let said = FlatPair::of_outlines(&disc, &IDENTITY, &disc, &at).map(|p| p.overlap(TOUCH));
    assert!(!matches!(said, Some(Some(ref m)) if m.is_empty()), "{said:?}");
    // Parallel, the same discs are decided as before.
    let level = FlatPair::of_outlines(&disc, &IDENTITY, &disc, &shift(0.0, 0.0, 10.000_04)).expect("flat").overlap(TOUCH);
    assert_eq!(level.map(|m| m.is_empty()), Some(true));
}

/// A pin in the bore of a plate 4 x 4 x 1, with the touch band the engine gives there (a millionth of
/// the plate's size, less than the depth of an overlap): 0.00001 wider than the bore is a touch, 0.00005 is
/// an overlap, and 0.00001 narrower is clear.
#[test]
fn a_pin_a_touch_wider_than_its_bore_is_no_overlap() {
    let v = Vec2::new;
    let touch = 1e-6 * 4.0_f64.det_hypot(4.0).det_hypot(1.0);
    let layer = |outer: Loop2, holes: Vec<Loop2>| Layer::new(0.0, 1.0, vec![Region2 { outer, holes }]);
    let plate = layer(rect(0.0, 0.0, 4.0, 4.0), vec![Loop2::circle(v(2.0, 2.0), 0.5).reversed()]);
    for (radius, hit) in [(0.500_01, false), (0.500_05, true), (0.499_99, false)] {
        let pin = layer(Loop2::circle(v(2.0, 2.0), radius), Vec::new());
        assert_eq!(pair::overlap(&plate, &pin, touch), Some(hit), "{radius}");
        assert_eq!(pair::overlap(&pin, &plate, touch), Some(hit), "{radius}, the other way round");
    }
}

/// Two plates 10 x 4 with a bore away from the corner, one moved corner into corner of the other: by
/// 0.00003 each way its corner is that deep in the other, deeper than a touch; by 0.00001 it is not.
#[test]
fn plates_corner_into_corner_overlap_once_deeper_than_a_touch() {
    let part = plate(rect(0.0, 0.0, 10.0, 4.0), vec![Loop2::circle(Vec2::new(3.0, 2.0), 0.5)], 0.0, 5.0);
    for (depth, hit) in [(3e-5, true), (1e-5, false)] {
        let at = shift(10.0 - depth, 4.0 - depth, 1.0);
        let said = outlines_say(&part, &part, &at);
        eprintln!("corner {depth}: outlines {said}, solids {:?}", shared_volume(&part, &part, &at));
        assert_eq!(said, hit, "{depth}");
    }
}

/// Two round walls about one centre 0.000008 apart, a wall that thin: a section that shows one of
/// them does not show both. A wall in two faces of one radius shows in one loop.
#[test]
fn one_loop_does_not_stand_for_two_walls_a_hair_apart() {
    let c = Vec2::ZERO;
    let circle = |radius: f64| Trace { lo: 0.0, hi: 10.0, of: Mark::Circle { center: c, radius } };
    let (outer, inner) = (Loop2::circle(c, 5.0), Loop2::circle(c, 5.0 - 8e-6).reversed());
    let section = |loops: Vec<Loop2>| Layer::new(0.0, 10.0, loops.into_iter().map(|outer| Region2 { outer, holes: Vec::new() }).collect());
    let walls = [circle(5.0), circle(5.0 - 8e-6)];
    let ring = Layer::new(0.0, 10.0, vec![Region2 { outer: outer.clone(), holes: vec![inner.clone()] }]);
    assert!(is_whole(&ring, 5.0, &walls));
    assert!(!is_whole(&section(vec![outer.clone()]), 5.0, &walls), "without the inner wall");
    assert!(!is_whole(&section(vec![inner]), 5.0, &walls), "without the outer wall");
    assert!(is_whole(&section(vec![outer]), 5.0, &[circle(5.0), circle(5.0)]), "one wall in two faces");
}

/// A plate 40 x 30 x 10 with a hole of radius 2 across it along y, its axis at x = 20, z = 5.
fn cross_drilled() -> Body {
    less(&plate(rect(0.0, 0.0, 40.0, 30.0), Vec::new(), 0.0, 10.0), &across_y(20.0, 5.0, 2.0))
}

/// The same plate with the hole countersunk where it enters the side at y = 0: a cone of 90 degrees, 4
/// round there, the hole's 2 at y = 2, its apex at y = 4.
fn countersunk() -> Body {
    let v = Vec2::new;
    let plane = Plane { origin: Vec3::new(20.0, 0.0, 5.0), x: Vec3::X, y: Vec3::Y };
    let cone = Region2 { outer: Loop2::polygon(&[v(0.0, -1.0), v(5.0, -1.0), v(0.0, 4.0)]), holes: Vec::new() };
    let cone = solidcraft_kernel::revolve(&plane, &[cone], v(0.0, 0.0), v(0.0, 1.0), TAU).unwrap();
    less(&cross_drilled(), &cone[0])
}

/// On a plate 50 m long, levels up to 0.00005 apart are too near to tell apart, which is more than the
/// depth of a touch. A hole that ends 0.00004 above where another starts leaves the plate unread along
/// z, as caps that near do; holes that end at one level, or well apart, are read, and so are the same
/// two holes in a short plate.
#[test]
fn holes_across_a_very_long_plate_ending_too_near_each_other_are_not_read() {
    let drilled = |long: f64, above: f64| {
        let body = plate(rect(0.0, 0.0, long, 30.0), Vec::new(), 0.0, 20.0);
        less(&less(&body, &across_y(10.0, 8.0 + above, 5.0)), &across_y(30.0, 15.0, 2.0))
    };
    for (long, above, read) in [(50_000.0, 4e-5, false), (50_000.0, 0.0, true), (50_000.0, 0.5, true), (40.0, 4e-5, true)] {
        assert_eq!(flat_along_z(&drilled(long, above)), read, "{long} {above}");
    }
}

fn flat_along_z(b: &Body) -> bool {
    outlines(b).iter().any(|o| parallel(o.plane.normal(), Vec3::Z))
}

/// The layer a hole across passes is cut at the hole's lowest and highest level, and keeps the plate's
/// 1200 mm2 as the most there can be and less the hole's band from side to side as the least: 4 x 30
/// of the hole, 8 x 30 of its countersink, which reaches from z = 1 to 9.
#[test]
fn a_hole_across_is_read_with_the_most_and_the_least_there_is() {
    let drilled = cross_drilled();
    assert_layers(&drilled, &[(7.0, 10.0, 1200.0), (3.0, 7.0, 1200.0), (0.0, 3.0, 1200.0)]);
    assert_least(&drilled, &[None, Some(1080.0), None]);
    // Along y the hole is a wall, and that reading comes first.
    let read = outlines(&drilled);
    assert_eq!(read.len(), 3);
    assert!(parallel(read[0].plane.normal(), Vec3::Y) && read[0].layers.iter().all(|l| l.least.is_none()));
    let sunk = countersunk();
    let whole = [(9.0, 10.0), (7.0, 9.0), (3.0, 7.0), (1.0, 3.0), (0.0, 1.0)].map(|(lo, hi)| (lo, hi, 1200.0));
    assert_layers(&sunk, &whole);
    assert_least(&sunk, &[None, Some(960.0), Some(960.0), Some(960.0), None]);
    // A cone along y is no wall: it is read along z and x alone.
    assert!(outlines(&sunk).iter().all(|o| !parallel(o.plane.normal(), Vec3::Y)));
}

/// What the outlines make of `b`, placed by `at`, against `a` where it is, asked both ways round, and
/// what the solids make of it, which has to be the same where the outlines decide. `None`: undecided.
fn outlines_decide(a: &Body, b: &Body, at: &Mat) -> (Option<bool>, Option<bool>) {
    let (oa, ob) = (outlines(a), outlines(b));
    let found = [(&oa, &IDENTITY, &ob, at), (&ob, at, &oa, &IDENTITY)]
        .map(|(x, fx, y, fy)| FlatPair::of_outlines(x, fx, y, fy).expect("both flat").overlap(TOUCH).map(|met| !met.is_empty()));
    assert_eq!(found[0], found[1], "the other way round");
    let solids = shared_volume(a, b, at).map(|v| v > 0.0);
    if let (Some(hit), Some(solid)) = (found[0], solids) {
        assert_eq!(hit, solid, "{at:?}");
    }
    (found[0], solids)
}

/// A pin 1.8 thick and 2 long, upright, against the countersunk plate, read along z alone: the two are
/// clear where the most there can be of the plate is, and overlap where the least there is does; where
/// the most overlaps and the least does not they are undecided, a pin in the hole as much as one in the
/// material over it beside the countersink.
#[test]
fn a_part_against_a_hole_across_is_undecided_where_the_most_and_the_least_differ() {
    let plate = countersunk();
    let pin = round(0.0, 0.0, 0.9, -1.0, 1.0);
    assert_eq!(outlines(&pin).len(), 1);
    for (x, z, outlines_say, solids_say) in [
        // Above, below and beside the plate, and in its material away from the hole.
        (20.0, 15.0, Some(false), false),
        (20.0, -1.5, Some(false), false),
        (45.0, 5.0, Some(false), false),
        (25.5, 5.0, Some(true), true),
        (5.0, 8.0, Some(true), true),
        // Into the layer over the countersink's band.
        (20.0, 9.5, Some(true), true),
        // In the hole, its corners 1.35 from the axis.
        (20.0, 5.0, None, false),
        // In the material over the hole, and beside it within the countersink's band.
        (20.0, 8.0, None, true),
        (22.5, 5.0, None, true),
    ] {
        let (found, solids) = outlines_decide(&plate, &pin, &shift(x, 15.0, z));
        assert_eq!(found, outlines_say, "{x} {z}");
        assert_eq!(solids, Some(solids_say), "{x} {z}");
    }
}

/// The gap from a pin to the drilled plate is told beside the plate and over it, where the most there
/// can be and the least there is are as far, and in the hole for a move that keeps its levels: from
/// z = 4 to 6, 1 from the axis, the hole is sqrt 3 either side of it all through, so the pin is that
/// less 0.9 off its walls in the plane, and a short move along the hole is known clear. In space its top
/// corner is 2 - sqrt(0.9^2 + 1), about 0.655, from the wall, where the hole is narrower: for a move
/// that changes its levels the gap in the hole is not told, and a short move up is not known clear.
#[test]
fn a_gap_to_a_part_with_a_hole_across_is_told_beside_it_over_it_and_in_it() {
    let (plate, pin) = (outlines(&cross_drilled()), outlines(&round(0.0, 0.0, 0.9, -1.0, 1.0)));
    let pair = |x: f64, y: f64, z: f64| FlatPair::of_outlines(&plate, &IDENTITY, &pin, &shift(x, y, z)).unwrap();
    for kept in [true, false] {
        let gap = |x: f64, z: f64| pair(x, 15.0, z).gap(&MetLayers::default(), kept);
        assert!((gap(50.0, 5.0).unwrap() - 9.1).abs() < 1e-9);
        assert!((gap(20.0, 12.0).unwrap() - 1.0).abs() < 1e-9);
        let inside = gap(20.0, 5.0);
        if kept {
            assert!((inside.unwrap() - (3_f64.sqrt() - 0.9)).abs() < 1e-9);
        } else {
            assert_eq!(inside, None);
        }
    }
    let none = MetLayers::default();
    let (here, along, up) = (pair(20.0, 15.0, 5.0), pair(20.0, 15.1, 5.0), pair(20.0, 15.0, 5.1));
    assert!(here.is_narrowed() && here.keeps_levels(&along) && !here.keeps_levels(&up));
    assert!(here.apart_until(&along, &none, 0.1));
    assert!(!here.apart_until(&up, &none, 0.1));
    assert!(pair(20.0, 15.0, 12.0).apart_until(&pair(25.0, 15.0, 12.0), &none, 5.0));
}

/// Faces across z that are not the whole wall of a hole leave the plate unread along z: a hole a slot
/// opens from the top, half a hole in its end, the same with a hole drilled into it from the top, a
/// rounded edge, a boss out of its side and a pipe through it (the material inside their walls). (The
/// kernel cuts the pierced half hole into two faces of one loop each; one face with the pierced loop
/// inside would have two loops, neither of which goes round the axis.)
#[test]
fn what_is_not_the_whole_wall_of_a_hole_across_is_not_read() {
    let base = || plate(rect(0.0, 0.0, 40.0, 30.0), Vec::new(), 0.0, 10.0);
    assert!(flat_along_z(&cross_drilled()));
    let slotted = less(&cross_drilled(), &plate(rect(19.0, -1.0, 2.0, 32.0), Vec::new(), 5.0, 11.0));
    let half = less(&base(), &across_y(40.0, 5.0, 2.0));
    let pierced = less(&half, &round(38.8, 15.0, 0.5, 5.0, 11.0));
    let rounded = solidcraft_kernel::fillet(&base(), &[Vec3::new(40.0, 15.0, 10.0)], 1.0).unwrap();
    let boss = joined(&base(), &solidcraft_kernel::cylinder(Vec3::new(20.0, -5.0, 5.0), Vec3::Y, 3.0, 5.0).unwrap());
    let piped = joined(&base(), &solidcraft_kernel::cylinder(Vec3::new(20.0, -5.0, 5.0), Vec3::Y, 3.0, 40.0).unwrap());
    let pipe = less(&piped, &across_y(20.0, 5.0, 2.0));
    for (name, part) in [("slotted", slotted), ("half", half), ("pierced", pierced), ("rounded", rounded), ("boss", boss), ("pipe", pipe)] {
        assert!(!flat_along_z(&part), "{name}");
        // Each is still read along y, where its round faces are walls.
        assert!(outlines(&part).iter().any(|o| parallel(o.plane.normal(), Vec3::Y)), "{name}");
    }
}

/// Which side of a hole's wall its material is on is asked only of a part whose outline is read
/// otherwise, as each answer takes a time that grows with the size of the part. A plate 200 x 200 x 5
/// with round holes through it from top to bottom, each at its own x and y, has them across along x and
/// along y: with 3 it is read both ways and asks it once for each hole and way, with 40 or 80 the holes
/// end at more levels than are read and it asks it of none, so the count does not grow with the holes.
#[test]
fn a_part_with_many_holes_asks_the_side_of_their_walls_only_where_it_is_read() {
    let drilled = |n: u32| {
        let at = |k: u32| 10.0 + 180.0 * (f64::from(k) + 0.5) / f64::from(n);
        let holes = (0..n).map(|k| Loop2::circle(Vec2::new(at(k), at((k * 7 + 3) % n)), 1.0)).collect();
        plate(rect(0.0, 0.0, 200.0, 200.0), holes, 0.0, 5.0)
    };
    for (n, asked, read) in [(3, 6, 3), (40, 0, 1), (80, 0, 1)] {
        let part = drilled(n);
        SIDES_ASKED.with(|c| c.set(0));
        let outlines = outlines(&part);
        assert_eq!((SIDES_ASKED.with(std::cell::Cell::get), outlines.len()), (asked, read), "{n} holes");
        assert!(flat_along_z(&part), "{n} holes");
    }
}

/// Parts with holes across and plain ones against each other at scattered placements, either way up:
/// wherever the outlines decide, the solids say the same, and they decide most.
#[test]
fn scattered_pairs_with_holes_across_are_decided_as_their_solids() {
    let pin = joined(&round(0.0, 0.0, 3.0, -5.0, 12.0), &round(0.0, 0.0, 6.0, 12.0, 18.0));
    let parts = [
        countersunk(),
        cross_drilled(),
        less(&pin, &across_y(0.0, 0.0, 1.0)),
        plate(rect(0.0, 0.0, 12.0, 6.0), Vec::new(), 0.0, 4.0),
        round(0.0, 0.0, 2.5, -3.0, 3.0),
    ];
    let part_outlines: Vec<_> = parts.iter().map(outlines).collect();
    let mut numbers = Numbers(0x0F1E_2D3C_4B5A_6978);
    let mut tasks = Vec::with_capacity(144);
    for i in 0..3 {
        for j in i..parts.len() {
            for k in 0..12 {
                let by = Vec3::new(50.0 * numbers.next() - 5.0, 40.0 * numbers.next() - 5.0, 24.0 * numbers.next() - 7.0);
                let at = turned(by, if k % 2 == 0 { 0.0 } else { PI }, TAU * numbers.next());
                tasks.push((i, j, at));
            }
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(8).min(tasks.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let seen = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let tasks = &tasks;
                let parts = &parts;
                let part_outlines = &part_outlines;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = [0usize; 3];
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(i, j, at)) = tasks.get(idx) else { break };
                            let (oa, ob) = (&part_outlines[i], &part_outlines[j]);
                            let found = [(oa, &IDENTITY, ob, &at), (ob, &at, oa, &IDENTITY)].map(|(x, fx, y, fy)| {
                                FlatPair::of_outlines(x, fx, y, fy).expect("both flat").overlap(TOUCH).map(|met| !met.is_empty())
                            });
                            assert_eq!(found[0], found[1], "the other way round");
                            let solids = shared_volume(&parts[i], &parts[j], &at).map(|v| v > 0.0);
                            if let (Some(hit), Some(solid)) = (found[0], solids) {
                                assert_eq!(hit, solid, "{at:?}");
                            }
                            local[found[0].map_or(2, usize::from)] += 1;
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().fold([0usize; 3], |mut acc, h| {
            let l = h.join().unwrap();
            for m in 0..3 {
                acc[m] += l[m];
            }
            acc
        })
    });
    assert!(seen[0] > 15 && seen[1] > 15 && seen[2] < seen[0] + seen[1], "{seen:?}");
}

/// A plate 5 thick whose nose is one cubic from (5, -5) to (5, 5), furthest out in its middle, at
/// (8.75, 0); its wall is swept from a spline.
fn nosed_plate() -> Body {
    let v = Vec2::new;
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: v(0.0, -5.0), b: v(5.0, -5.0) },
            Seg2::Cubic { p0: v(5.0, -5.0), p1: v(10.0, -3.0), p2: v(10.0, 3.0), p3: v(5.0, 5.0) },
            Seg2::Line { a: v(5.0, 5.0), b: v(0.0, 5.0) },
            Seg2::Line { a: v(0.0, 5.0), b: v(0.0, -5.0) },
        ],
    };
    plate(outer, Vec::new(), 0.0, 5.0)
}

/// The furthest along x a layer's outline reaches.
fn furthest_x(layer: &Layer) -> f64 {
    layer.segs.iter().map(|(_, b)| b.max.x).fold(f64::NEG_INFINITY, f64::max)
}

/// A plate with a spline nose is read along its thickness as one layer, held between an outline that
/// reaches past the nose and one that stops short of it, by no more than the band.
#[test]
fn a_plate_with_a_spline_nose_is_held_between_two_outlines() {
    let nose = nosed_plate();
    let read = outlines(&nose);
    assert_eq!(read.len(), 1);
    let [layer] = read[0].layers.as_slice() else { panic!("one layer") };
    assert!(layer.curved && layer.least.is_some() && !layer.holed());
    let (most, least) = (furthest_x(layer), furthest_x(layer.least()));
    let band = BAND * nose.size();
    assert!(least <= 8.75 && 8.75 <= most && most - least <= band, "{least} {most} {band}");
}

/// The nose plate before a block, its face square to x: clear of it by a gap the outlines give within
/// the band, and pushed into it further than a touch, overlapping it, as the solids say.
#[test]
fn a_spline_nose_before_a_block_is_as_far_from_it_as_the_band_allows() {
    let (nose, block) = (nosed_plate(), plate(rect(0.0, -10.0, 10.0, 20.0), Vec::new(), 0.0, 5.0));
    let (on_nose, on_block) = (outlines(&nose), outlines(&block));
    let band = BAND * nose.size();
    for gap in [1.0, 1e-2, 1e-3, 1e-4, 3.0 * band] {
        let pair = FlatPair::of_outlines(&on_nose, &IDENTITY, &on_block, &shift(8.75 + gap, 0.0, 0.0)).unwrap();
        let met = pair.overlap(TOUCH).expect("decided");
        assert!(met.is_empty());
        let told = pair.gap(&met, false).unwrap();
        assert!(told <= gap + 1e-12 && told >= gap - band, "{gap}: {told}");
    }
    for depth in [1e-3, 0.1, 2.0] {
        assert!(both_say(&nose, &block, &shift(8.75 - depth, 0.0, 0.0)), "{depth}");
    }
}

/// A bar placed about the nose plate, turned every way and over: where the outlines decide, it is as
/// the solids have it.
#[test]
fn bars_placed_about_a_spline_nose_are_decided_as_their_solids() {
    let (nose, bar) = (nosed_plate(), plate(rect(0.0, -1.0, 3.0, 2.0), Vec::new(), -1.0, 6.0));
    let (on_nose, on_bar) = (outlines(&nose), outlines(&bar));
    let mut numbers = Numbers(0x0DDB_1A5E_5BAD_5EED);
    let ats: Vec<Mat> = (0..80)
        .map(|k| {
            let by = Vec3::new(5.0 + 6.0 * numbers.next(), 12.0 * numbers.next() - 6.0, 0.0);
            turned(by, if k % 2 == 0 { 0.0 } else { PI }, TAU * numbers.next())
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(8).min(ats.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let seen = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let ats = &ats;
                let (nose, bar) = (&nose, &bar);
                let (on_nose, on_bar) = (&on_nose, &on_bar);
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = [0usize; 2];
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&at) = ats.get(idx) else { break };
                            let Some(met) = FlatPair::of_outlines(on_nose, &IDENTITY, on_bar, &at).unwrap().overlap(TOUCH) else { continue };
                            let hit = !met.is_empty();
                            assert_eq!(shared_volume(nose, bar, &at).map(|v| v > 0.0), Some(hit), "{at:?}");
                            local[usize::from(hit)] += 1;
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().fold([0usize; 2], |mut acc, h| {
            let l = h.join().unwrap();
            acc[0] += l[0];
            acc[1] += l[1];
            acc
        })
    });
    assert!(seen[0] > 20 && seen[1] > 20, "{seen:?}");
}

/// Parts of many kinds: with one direction they are flat along or several, of one layer or more, with holes
/// across, round and countersunk, with one that is no whole hole, with curved walls, in lumps, in short and
/// very long; and those not read at all.
fn parts() -> Vec<(&'static str, Body)> {
    let base = || plate(rect(0.0, 0.0, 40.0, 30.0), Vec::new(), 0.0, 10.0);
    let half = less(&base(), &across_y(40.0, 5.0, 2.0));
    let comb = (0..4).fold(base(), |b, k| joined(&b, &plate(rect(10.0 * f64::from(k), 0.0, 5.0, 30.0), Vec::new(), 10.0, 16.0)));
    let toothed = less(&comb, &round(37.0, 15.0, 1.0, -1.0, 17.0));
    let twice = less(&cross_drilled(), &solidcraft_kernel::cylinder(Vec3::new(-1.0, 8.0, 5.0), Vec3::X, 1.5, 15.0).unwrap());
    let lumps = joined(&base(), &plate(rect(0.0, 0.0, 40.0, 30.0), Vec::new(), 14.0, 20.0));
    let six = plate(
        Loop2::polygon(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|k: f64| Vec2::new((k * PI / 3.0).det_cos(), (k * PI / 3.0).det_sin()) * 9.0)),
        Vec::new(),
        0.0,
        6.0,
    );
    let halves = less(&base(), &plate(rect(-1.0, 10.0, 42.0, 5.0), Vec::new(), 4.0, 11.0));
    let edge = |x: f64, y: f64, z: f64| solidcraft_kernel::fillet(&base(), &[Vec3::new(x, y, z)], 1.0).unwrap();
    vec![
        ("block", base()),
        ("disc", round(20.0, 15.0, 9.0, 0.0, 10.0)),
        ("drilled", cross_drilled()),
        ("countersunk", countersunk()),
        ("half a hole", half),
        ("comb", comb),
        ("drilled comb", toothed),
        ("drilled twice", twice),
        ("lumps", lumps),
        ("hexagon", six),
        ("slot", halves),
        ("rounded along y", edge(40.0, 15.0, 10.0)),
        ("rounded along x", edge(20.0, 30.0, 10.0)),
        ("spline nose", nosed_plate()),
        ("ball", solidcraft_kernel::sphere(Vec3::new(5.0, 5.0, 5.0), 5.0).unwrap()),
        ("long", plate(rect(0.0, 0.0, 50_000.0, 30.0), Vec::new(), 0.0, 20.0)),
    ]
}

/// The least the rank of an outline can be, told before it is read, is no more than its rank. It is mostly
/// the rank itself: less where holes across cut a layer into more pieces, or a countersunk one passes.
#[test]
fn the_least_the_rank_of_an_outline_can_be_is_no_more_than_its_rank() {
    let (mut read, mut equal) = (0, 0);
    for (name, body) in parts() {
        let directions = Directions::of(&body);
        let part = Part { body: &body, directions: &directions };
        for (least, rank) in part.least_and_ranks() {
            // (A direction without an outline comes nowhere.)
            let Some(rank) = rank else { continue };
            assert!(least.is_some_and(|least| least <= rank), "{name}: {least:?} {rank:?}");
            (read, equal) = (read + 1, equal + usize::from(least == Some(rank)));
        }
    }
    assert!(read > 25 && 3 * equal > 2 * read, "{equal} of {read}");
}

/// Two parts read along a direction only when they need it are compared along the ones they are compared
/// along with every direction of both read, or along none as then, whichever way they stand; and what one
/// comparison left read or unread makes no difference to the next. Fewer directions are read.
#[test]
fn parts_read_along_a_direction_when_they_need_it_are_compared_as_with_every_one_read() {
    let parts = parts();
    let whole: Vec<Vec<Outline>> = parts.iter().map(|(_, b)| outlines(b)).collect();
    let stands = [
        IDENTITY,
        shift(3.0, 60.0, 2.0),
        turned(Vec3::ZERO, 0.0, 0.5),
        turned(Vec3::ZERO, 0.5, 0.0),
        turned(Vec3::ZERO, FRAC_PI_2, 0.0),
        turned(Vec3::ZERO, 0.0, FRAC_PI_2),
        turned(Vec3::ZERO, FRAC_PI_2, FRAC_PI_2),
        turned(Vec3::ZERO, 0.4, 1.1),
    ];
    let normals = |x: &Outline, y: &Outline| (x.plane.normal(), y.plane.normal());
    let kept: Vec<Directions> = parts.iter().map(|(_, b)| Directions::of(b)).collect();
    let (mut compared, mut read, mut all) = (0, 0, 0);
    for (i, (name, a)) in parts.iter().enumerate() {
        for (j, (other, b)) in parts.iter().enumerate() {
            for (k, at) in stands.iter().enumerate() {
                let (wa, wb) = (&whole[i], &whole[j]);
                let want = FlatPair::of_outlines(wa, &IDENTITY, wb, at);
                let fresh = [Directions::of(a), Directions::of(b)];
                for [da, db] in [[&fresh[0], &fresh[1]], [&kept[i], &kept[j]]] {
                    let (pa, pb) = (Part { body: a, directions: da }, Part { body: b, directions: db });
                    let found = FlatPair::between(pa, &IDENTITY, pb, at);
                    let after = da.read() + db.read();
                    FlatPair::between(pa, &IDENTITY, pb, at);
                    assert_eq!(da.read() + db.read(), after, "{name}, {other}, {k}: read again");
                    assert_eq!(found.is_some(), want.is_some(), "{name}, {other}, {k}");
                    let (Some(found), Some(want)) = (&found, &want) else { continue };
                    let (fa, fb) = found.along_indices();
                    let (ga, gb) = want.along_indices();
                    assert_eq!(normals(pa.outline(fa).unwrap(), pb.outline(fb).unwrap()), normals(&wa[ga], &wb[gb]), "{name}, {other}, {k}");
                    assert_eq!(format!("{:?}", found.layers()), format!("{:?}", want.layers()), "{name}, {other}, {k}");
                    compared += 1;
                }
                read += fresh[0].read() + fresh[1].read();
                all += wa.len() + wb.len();
            }
        }
    }
    assert!(compared > 2000 && 5 * read < 3 * all, "{compared} compared, {read} read, {all} outlines");
}

/// Where a direction may come first and something passes across, the part of fewer faces is read along it
/// first: here a notch round about an axis out of the part leaves it no outline along x, and the other, with
/// holes across x, is read along z alone, which the two are compared along.
#[test]
fn a_direction_one_part_has_no_outline_along_is_not_read_of_the_other() {
    let stepped = |b: Body| joined(&b, &plate(rect(0.0, 2.0, 40.0, 5.0), Vec::new(), 10.0, 14.0));
    let base = || plate(rect(0.0, 0.0, 40.0, 30.0), Vec::new(), 0.0, 10.0);
    let notched = stepped(less(&base(), &round(40.5, 15.0, 2.0, -1.0, 11.0)));
    let holed = stepped([12.0, 20.0, 28.0].iter().fold(base(), |b, x| less(&b, &round(*x, 15.0, 2.0, -1.0, 11.0))));
    for turned_round in [false, true] {
        let (da, db) = (Directions::of(&notched), Directions::of(&holed));
        let (a, b) = (Part { body: &notched, directions: &da }, Part { body: &holed, directions: &db });
        let (first, second) = if turned_round { (b, a) } else { (a, b) };
        let pair = FlatPair::between(first, &IDENTITY, second, &shift(0.0, 50.0, 0.0)).unwrap();
        let along = first.outline(pair.along_indices().0).unwrap();
        assert!(parallel(along.plane.normal(), Vec3::Z));
        assert_eq!(db.read(), 1);
        assert_eq!(da.read(), if turned_round { 1 } else { 2 });
    }
}
