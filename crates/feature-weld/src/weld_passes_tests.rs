//! Pass layout: a single-V groove's weld shown as passes 1, 2, 3: one piece each, numbered root
//! first, every point of the weld in a pass, no pass in a part, the cap standing proud; one pass
//! holding the whole weld; the same passes in a turned frame; layouts refused; passes kept to the
//! weld; the standard's single-pass limits and the layouts laid by themselves.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_kernel::profiles::ProfileCurve;

use super::*;

const T: f64 = 12.0;
const GAP: f64 = 2.0;
const LEN: f64 = 40.0;

fn vol(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The polygon `p` in the plane z = 0, extruded LEN along z.
fn prism(p: &[[f64; 2]]) -> Body {
    let curves: Vec<ProfileCurve> = (0..p.len())
        .map(|i| ProfileCurve::Line { start: [p[i][0], p[i][1], 0.0], end: [p[(i + 1) % p.len()][0], p[(i + 1) % p.len()][1], 0.0] })
        .collect();
    profiles::extrude_curves(&curves, [0.0, 0.0, 1.0], LEN, true).unwrap()
}

/// A single-V butt joint, t 12, 60 degrees, gap 2, along z: the two plates and the weld filling
/// the groove flush.
fn vee() -> (Body, Body, Body) {
    let b = 30f64.to_radians().det_tan() * T;
    let left = prism(&[[-30.0, -T], [-GAP / 2.0, -T], [-GAP / 2.0 - b, 0.0], [-30.0, 0.0]]);
    let right = prism(&[[30.0, -T], [30.0, 0.0], [GAP / 2.0 + b, 0.0], [GAP / 2.0, -T]]);
    let weld = prism(&[[-GAP / 2.0, -T], [GAP / 2.0, -T], [GAP / 2.0 + b, 0.0], [-GAP / 2.0 - b, 0.0]]);
    (left, right, weld)
}

fn frame() -> Plane {
    Plane::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)).unwrap()
}

/// What is left of `body` with every one of `cutters` taken away (0 for nothing).
fn left_over(body: &Body, cutters: &[&Body]) -> f64 {
    let mut rest = body.clone();
    for c in cutters {
        match solidcraft_kernel::boolean(&rest, c, BoolOp::Cut).unwrap() {
            Some(r) => rest = r,
            None => return 0.0,
        }
    }
    vol(&rest)
}

#[test]
fn a_v_groove_s_passes_fill_it_round_bead_on_round_bead() {
    let (left, right, weld) = vee();
    let weld_vol = vol(&weld);
    let passes = weld_passes(&weld, &frame(), &[&left, &right], &[1, 2, 3]).unwrap();
    assert_eq!(passes.iter().map(|p| (p.layer, p.number)).collect::<Vec<_>>(), vec![(0, 1), (1, 2), (1, 3), (2, 4), (2, 5), (2, 6)]);
    for p in &passes {
        assert_eq!(p.body.lumps().unwrap().len(), 1, "pass {}", p.number);
    }
    let pass_recs: Vec<_> = passes.iter().map(|p| (p.number, p.body.try_record().unwrap().clone())).collect();
    let plate_recs = [left.try_record().unwrap().clone(), right.try_record().unwrap().clone()];
    let pairs: Vec<(usize, usize)> = (0..pass_recs.len()).flat_map(|k| (k + 1..pass_recs.len()).map(move |m| (k, m))).collect();
    let mid = pairs.len() / 2;
    let check_pairs = |slice: &[(usize, usize)]| {
        let bodies: Vec<_> = pass_recs.iter().map(|(n, r)| (*n, Body::from_record(r.clone()).unwrap())).collect();
        for &(k, m) in slice {
            let (nk, ref bk) = bodies[k];
            let (nm, ref bm) = bodies[m];
            let shared = solidcraft_kernel::boolean(bk, bm, BoolOp::Intersect).unwrap().map_or(0.0, |b| vol(&b));
            assert!(shared <= 1e-9 * weld_vol, "passes {nk} and {nm} share {shared}");
        }
    };
    std::thread::scope(|sc| {
        // no pass reaches into a plate (split across 2 workers with independent Bodies)
        let h_plates_a = sc.spawn(|| {
            let parts = [Body::from_record(plate_recs[0].clone()).unwrap(), Body::from_record(plate_recs[1].clone()).unwrap()];
            for (num, rec) in &pass_recs[..3] {
                let body = Body::from_record(rec.clone()).unwrap();
                for part in &parts {
                    let inside = solidcraft_kernel::boolean(&body, part, BoolOp::Intersect).unwrap().map_or(0.0, |b| vol(&b));
                    assert!(inside <= 1e-9 * weld_vol, "pass {num} enters a plate by {inside}");
                }
            }
        });
        let h_plates_b = sc.spawn(|| {
            let parts = [Body::from_record(plate_recs[0].clone()).unwrap(), Body::from_record(plate_recs[1].clone()).unwrap()];
            for (num, rec) in &pass_recs[3..] {
                let body = Body::from_record(rec.clone()).unwrap();
                for part in &parts {
                    let inside = solidcraft_kernel::boolean(&body, part, BoolOp::Intersect).unwrap().map_or(0.0, |b| vol(&b));
                    assert!(inside <= 1e-9 * weld_vol, "pass {num} enters a plate by {inside}");
                }
            }
        });
        // no two passes share material (the cuts left out between passes whose boxes stay clear
        // took nothing from them)
        let h_pairs_a = sc.spawn(|| check_pairs(&pairs[..mid]));
        let h_pairs_b = sc.spawn(|| check_pairs(&pairs[mid..]));
        // every point of the weld lies in a pass
        let bodies: Vec<&Body> = passes.iter().map(|p| &p.body).collect();
        assert!(left_over(&weld, &bodies) <= 1e-9 * weld_vol, "the passes leave a gap in the weld");
        // the cap passes stand proud of the weld's face (y = 0)
        for p in &passes[3..] {
            assert!(p.body.exact_bounds().unwrap().max.y > 0.1, "cap pass {} is not proud", p.number);
        }
        h_plates_a.join().unwrap();
        h_plates_b.join().unwrap();
        h_pairs_a.join().unwrap();
        h_pairs_b.join().unwrap();
    });
}

#[test]
fn one_pass_holds_the_whole_weld() {
    let (left, right, weld) = vee();
    let passes = weld_passes(&weld, &frame(), &[&left, &right], &[1]).unwrap();
    assert_eq!(passes.len(), 1);
    assert!(left_over(&weld, &[&passes[0].body]) <= 1e-9 * vol(&weld));
}

#[test]
fn the_passes_turn_with_the_frame() {
    let (left, right, weld) = vee();
    let flat: Vec<f64> = weld_passes(&weld, &frame(), &[&left, &right], &[1, 2]).unwrap().iter().map(|p| vol(&p.body)).collect();
    let turn = affine::rotation([5.0, -3.0, 2.0], [1.0, 2.0, 3.0], 0.7).unwrap();
    let moved = |b: &Body| transform_matrix(b, turn).unwrap();
    let f = frame();
    let at = |p: Vec3| {
        let q = affine::apply_point(&turn, [p.x, p.y, p.z]);
        Vec3::new(q[0], q[1], q[2])
    };
    let dir = |v: Vec3| {
        let (a, o) = (at(v), at(Vec3::new(0.0, 0.0, 0.0)));
        Vec3::new(a.x - o.x, a.y - o.y, a.z - o.z)
    };
    let turned_frame = Plane::new(at(f.origin), dir(f.x), dir(f.y)).unwrap();
    let turned = weld_passes(&moved(&weld), &turned_frame, &[&moved(&left), &moved(&right)], &[1, 2]).unwrap();
    for (a, b) in flat.iter().zip(&turned) {
        assert!((a - vol(&b.body)).abs() <= 1e-6 * a, "pass {}: {a} turned {}", b.number, vol(&b.body));
    }
}

/// W203: the section a weld was made from lays the passes its body's own reading lays, each with
/// as many faces, and they add up to the weld: the V's area T (GAP + T tan 30°), LEN long.
#[test]
fn a_section_known_beforehand_lays_the_same_passes_w203prism() {
    let (_, _, weld) = vee();
    let b = 30f64.to_radians().det_tan() * T;
    let corners = [[-GAP / 2.0, -T], [GAP / 2.0, -T], [GAP / 2.0 + b, 0.0], [-GAP / 2.0 - b, 0.0]].map(|[x, y]| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let known = Section::prism(&frame(), &region, [0.0, LEN]).passes(&[], &[1, 2]).unwrap();
    let read = Section::straight(&weld, &frame()).unwrap().passes(&[], &[1, 2]).unwrap();
    assert_eq!((known.len(), read.len()), (3, 3));
    for (k, r) in known.iter().zip(&read) {
        assert_eq!((k.layer, k.number, k.body.face_count()), (r.layer, r.number, r.body.face_count()));
        assert!((vol(&k.body) - vol(&r.body)).abs() <= 1e-6 * vol(&r.body), "pass {}: {} read {}", k.number, vol(&k.body), vol(&r.body));
    }
    let (sum, whole) = (known.iter().map(|p| vol(&p.body)).sum::<f64>(), T * (GAP + b) * LEN);
    assert!((sum - whole).abs() <= 1e-6 * whole, "passes {sum}, the V {whole}");
}

/// W808: the passes are worked out side by side and come in the order they are laid, and a layer the weld does not reach
/// is refused as before. A fillet's section of throat 15 with its layers side by side: corners (0, 0), (15, 15) and
/// (15, -15), 225 mm2. Four layers of 7.5, their middles at y -11.25, -3.75, 3.75 and 11.25, with 1, 2, 3 and 4 passes, each
/// inside its ellipse: at most 7.5 / sqrt 2 = 5.303 from its layer's middle. Two strips of a section at y 0 to 1 and 9 to
/// 10, in three layers: nothing in the middle one, from 3.3 to 6.7.
#[test]
fn passes_worked_out_side_by_side_keep_their_order_and_refusals_w808() {
    let region = |p: &[[f64; 2]]| Region2 { outer: Loop2::polygon(&p.iter().map(|&[x, y]| Vec2::new(x, y)).collect::<Vec<_>>()), holes: Vec::new() };
    let fillet = Section::prism(&frame(), &region(&[[0.0, 0.0], [15.0, -15.0], [15.0, 15.0]]), [0.0, LEN]);
    let passes = fillet.passes(&[], &[1, 2, 3, 4]).unwrap();
    let laid: Vec<(usize, usize)> = passes.iter().map(|p| (p.layer, p.number)).collect();
    assert_eq!(laid, [(0, 1), (1, 2), (1, 3), (2, 4), (2, 5), (2, 6), (3, 7), (3, 8), (3, 9), (3, 10)]);
    for p in &passes {
        let (b, middle) = (p.body.exact_bounds().unwrap(), -11.25 + 7.5 * p.layer as f64);
        assert!(b.min.y > middle - 5.31 && b.max.y < middle + 5.31, "pass {} at {b:?}", p.number);
    }
    let sum: f64 = passes.iter().map(|p| vol(&p.body)).sum();
    assert!((sum - 225.0 * LEN).abs() <= 1e-6 * 225.0 * LEN, "passes {sum}");
    let mut strips = Section::prism(&frame(), &region(&[[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [0.0, 1.0]]), [0.0, LEN]);
    strips.regions.push(region(&[[0.0, 9.0], [4.0, 9.0], [4.0, 10.0], [0.0, 10.0]]));
    let got = strips.passes(&[], &[1, 1, 1]).map(|passes| passes.len());
    assert_eq!(got, Err(PassRefusal::Invalid("a layer the weld does not reach")));
}

/// ZN01: a wall of 5 on a plate, 2 apart, welded from both sides, each blended face the quarter of an ellipse from 2 up the wall
/// to 3.5 out on the plate: its middle stands (1 - 1/sqrt 2) x 3.5 = 1.0251 over the wall's edge, so the bead is 5 + 2.0503 high,
/// one pass, not 5 + 7, two. In two layers all the same, they meet half way, at -2.5 on the wall's sides, each with its own toe:
/// 5 x 2 + 2 x 14 (1 - pi / 4) = 16.0089 mm2 in all.
#[test]
fn a_blended_face_s_toe_is_no_height_to_lay_passes_in_zn01() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let segs = vec![
        line(at(2.0, -8.5), at(2.0, 3.5)),
        Seg2::Conic { a: at(2.0, 3.5), apex: at(2.0, 0.0), b: at(-2.0, 0.0), w: half },
        line(at(-2.0, 0.0), at(0.0, 0.0)),
        line(at(0.0, 0.0), at(0.0, -5.0)),
        line(at(0.0, -5.0), at(-2.0, -5.0)),
        Seg2::Conic { a: at(-2.0, -5.0), apex: at(2.0, -5.0), b: at(2.0, -8.5), w: half },
    ];
    let section = Section::prism(&frame(), &Region2 { outer: Loop2 { segs }, holes: Vec::new() }, [0.0, LEN]);
    let (height, width, area) = section.size().unwrap();
    let high = 5.0 + 7.0 * (1.0 - half);
    assert!((height - high).abs() < 1e-9 && (width - 4.0).abs() < 1e-6, "{height} high, {width} wide");
    assert_eq!(auto_layout(false, height, width, area, 0.0, pass_limits(None, None, false).as_ref(), None), None);
    let passes = section.passes(&[], &[1, 1]).unwrap();
    let bounds: Vec<_> = passes.iter().map(|p| p.body.exact_bounds().unwrap()).collect();
    assert!((bounds[0].min.y + 8.5).abs() < 1e-3 && (bounds[1].max.y - 3.5).abs() < 1e-3, "each toe in its own layer: {bounds:?}");
    assert!((bounds[0].max.y + 2.5).abs() < 1e-3, "they meet half way: {bounds:?}");
    let (sum, whole) = (passes.iter().map(|p| vol(&p.body)).sum::<f64>(), (10.0 + 28.0 * (1.0 - std::f64::consts::FRAC_PI_4)) * LEN);
    assert!((sum - whole).abs() <= 1e-6 * whole, "passes {sum}, the bead {whole}");
}

/// W25: the V whose right wall stands 4 further out at its far end than at its near one has the volume of its
/// middle section, T (GAP + 2 + T tan 30°) LEN, but no one section to lay its passes in: they were drawn as
/// straight prisms of the middle one.
#[test]
fn a_weld_that_widens_evenly_along_it_is_not_laid_in_straight_passes_w025widens() {
    let b = 30f64.to_radians().det_tan() * T;
    let at = |z: f64, out: f64| {
        let corners = [[-GAP / 2.0, -T], [GAP / 2.0 + out, -T], [GAP / 2.0 + b + out, 0.0], [-GAP / 2.0 - b, 0.0]].map(|[x, y]| Vec2::new(x, y));
        (frame().offset(z), Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() })
    };
    let weld = solidcraft_kernel::loft_regions(&[at(0.0, 0.0), at(LEN, 4.0)]).unwrap();
    let whole = T * (GAP + 2.0 + b) * LEN;
    assert!((vol(&weld) - whole).abs() <= 1e-6 * whole, "{} != {whole}", vol(&weld));
    let got = weld_passes(&weld, &frame(), &[], &[1, 2]);
    assert!(matches!(got, Err(PassRefusal::Invalid(_))), "{:?}", got.map(|p| p.len()));
}

/// W203: a ring's passes from its section alone, no ring made first: a section 4 wide from radius 40
/// to 48 turned about x holds π (48² - 40²) 4, and each pass runs all the way round.
#[test]
fn a_rings_passes_need_no_ring_w203turned() {
    let corners = [[0.0, 40.0], [4.0, 40.0], [4.0, 48.0], [0.0, 48.0]].map(|[x, y]| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let passes = Section::turned(&frame(), &region, Vec2::new(1.0, 0.0)).passes(&[], &[1, 1]).unwrap();
    assert_eq!(passes.len(), 2);
    let (sum, whole) = (passes.iter().map(|p| vol(&p.body)).sum::<f64>(), std::f64::consts::PI * (48.0 * 48.0 - 40.0 * 40.0) * 4.0);
    assert!((sum - whole).abs() <= 1e-6 * whole, "passes {sum}, the ring {whole}");
    for p in &passes {
        let b = p.body.exact_bounds().unwrap();
        assert!((b.min.y + b.max.y).abs() < 1e-6 && (b.min.z + b.max.z).abs() < 1e-6 && b.max.y <= 48.0 + 1e-6, "{b:?}");
    }
}

#[test]
fn layouts_out_of_range_are_refused() {
    let (left, right, weld) = vee();
    for layout in [vec![], vec![0], vec![1; MAX_LAYERS + 1], vec![MAX_PASSES_PER_LAYER + 1]] {
        let got = weld_passes(&weld, &frame(), &[&left, &right], &layout);
        assert!(matches!(got, Err(PassRefusal::Invalid(_))), "{layout:?}");
    }
}

#[test]
fn with_no_parts_the_passes_are_kept_to_the_weld_and_fill_it_exactly() {
    // pg2 group 5 task 3 and 5b task 1: the time with the room round the parts and kept to the
    // weld, printed for the run's log (`--nocapture`); laid out as 3D bodies, kept to the weld
    // took 2.9 s in the test build
    let (round_parts, (weld, passes, kept_elapsed)) = std::thread::scope(|sc| {
        let h_round = sc.spawn(|| {
            let (left, right, weld) = vee();
            let clock = std::time::Instant::now();
            weld_passes(&weld, &frame(), &[&left, &right], &[1, 2, 3]).unwrap();
            clock.elapsed()
        });
        let (_, _, weld) = vee();
        let clock = std::time::Instant::now();
        let passes = weld_passes(&weld, &frame(), &[], &[1, 2, 3]).unwrap();
        let kept_elapsed = clock.elapsed();
        (h_round.join().unwrap(), (weld, passes, kept_elapsed))
    });
    eprintln!("pass timing, 6 passes: room round the parts {round_parts:?}, kept to the weld {kept_elapsed:?}");
    assert_eq!(passes.len(), 6);
    // no pass outside the weld, and the passes, laid apart, add up to it
    let bodies: Vec<&Body> = passes.iter().map(|p| &p.body).collect();
    assert!(left_over(&weld, &bodies) <= 1e-9 * vol(&weld), "the passes leave a gap in the weld");
    let sum: f64 = passes.iter().map(|p| vol(&p.body)).sum();
    assert!((sum - vol(&weld)).abs() <= 1e-6 * vol(&weld), "passes {sum}, weld {}", vol(&weld));
}

/// AWS D1.1/D1.1M:2025 Tables 5.1 to 5.4, as read from the standard (mm).
#[test]
fn single_pass_limits_are_the_standard_s() {
    let l = |process: &str, position: Option<&str>, fillet: bool| {
        pass_limits(Some(process), position, fillet).map(|l| (l.root, l.fill, l.fillet, l.width))
    };
    // GMAW, Table 5.3: a fillet in PB 10, a groove in PA root 10, fill 6, split past 16
    assert_eq!(l("135", None, true), Some((8.0, 6.0, 10.0, Some(16.0))));
    assert_eq!(l("135", None, false), Some((10.0, 6.0, 12.0, Some(16.0))));
    assert_eq!(l("131-D", Some("PF"), false), Some((12.0, 6.0, 12.0, Some(25.0))));
    assert_eq!(l("135", Some("PE"), true), Some((8.0, 6.0, 8.0, Some(16.0))));
    // SMAW, Table 5.1: fill 5, no layer width
    assert_eq!(l("111", Some("PB"), true), Some((8.0, 5.0, 8.0, None)));
    // FCAW, Table 5.4: horizontal splits past 25
    assert_eq!(l("136", Some("PC"), false), Some((8.0, 6.0, 10.0, Some(25.0))));
    // SAW, Table 5.2: flat and horizontal only, root unlimited
    assert_eq!(l("121", Some("PA"), true), Some((f64::INFINITY, 6.0, 8.0, Some(16.0))));
    assert_eq!(l("121", Some("PF"), true), None);
    // a hybrid by its first process; TIG and laser: no limit held
    assert_eq!(l("135+52", None, true), l("135", None, true));
    for p in ["141", "52", "15"] {
        assert_eq!(l(p, None, true), None, "{p}");
    }
    // no process (none or blank): the panel's 135, its notice saying so (FO45: passes by themselves)
    let bare = |l: Option<PassLimits>| l.map(|l| (l.root, l.fill, l.fillet, l.width));
    for process in [None, Some(""), Some(" ")] {
        assert_eq!(bare(pass_limits(process, None, true)), l("135", None, true), "{process:?}");
        assert_eq!(bare(pass_limits(process, Some("PC"), false)), l("135", Some("PC"), false), "{process:?}");
    }
    assert_eq!(pass_limits(None, None, true).map(|l| l.table), Some("AWS D1.1:2025 Table 5.3, no process set: 135 taken"));
    assert_eq!(pass_limits(Some("135"), None, true).map(|l| l.table), Some("AWS D1.1:2025 Table 5.3"));
}

#[test]
fn a_weld_taller_than_one_pass_lays_is_laid_in_passes_by_itself() {
    let gmaw = pass_limits(Some("135"), None, false).unwrap();
    let fillet = pass_limits(Some("135"), None, true).unwrap();
    // (height, width, area, leg): a groove up to the root bead limit is one pass; past it, layers
    // no thicker than the fill
    assert_eq!(auto_layout(false, 10.0, 12.0, 60.0, 0.0, Some(&gmaw), None), None);
    assert_eq!(auto_layout(false, 12.0, 12.0, 72.0, 0.0, Some(&gmaw), None), Some(vec![1, 1]));
    // B49-1: turned or far from the origin the size read off the weld is a few nanometres off; at a
    // limit the count stays (10 the root's, 12 two fills of 6, a leg of 10), past it by a hundredth it
    // does not
    for off in [-2e-9, 2e-9] {
        assert_eq!(auto_layout(false, 10.0 + off, 12.0, 60.0, 0.0, Some(&gmaw), None), None, "{off}");
        assert_eq!(auto_layout(false, 12.0 + off, 12.0, 72.0, 0.0, Some(&gmaw), None), Some(vec![1, 1]), "{off}");
        assert_eq!(auto_layout(true, 7.0, 14.0, 24.5, 10.0 + off, Some(&fillet), None), None, "{off}");
    }
    assert_eq!(auto_layout(false, 10.01, 12.0, 60.0, 0.0, Some(&gmaw), None), Some(vec![1, 1]));
    assert_eq!(auto_layout(false, 12.01, 12.0, 72.0, 0.0, Some(&gmaw), None), Some(vec![1, 1, 1]));
    // a wide layer is split: 20 tall, 24 wide: four layers 6, 12, 18 and 24 wide, split past 16
    assert_eq!(auto_layout(false, 20.0, 24.0, 240.0, 0.0, Some(&gmaw), None), Some(vec![1, 1, 2, 2]));
    // passes ≈ area ÷ area per pass (6 × 16 = 96 for GMAW): a square groove 12 × 30 (360) needs
    // four, where its layers read as a V give three; the top layer takes the one more
    assert_eq!(auto_layout(false, 12.0, 30.0, 360.0, 0.0, Some(&gmaw), None), Some(vec![1, 3]));
    // a fillet up to the single-pass leg is one pass; a leg of 12 in PB: 1 then 2
    assert_eq!(auto_layout(true, 7.0, 14.0, 24.5, 10.0, Some(&fillet), None), None);
    assert_eq!(auto_layout(true, 8.5, 17.0, 72.0, 12.0, Some(&fillet), None), Some(vec![1, 2]));
    assert_eq!(auto_layout(true, 17.0, 34.0, 288.0, 24.0, Some(&fillet), None), Some(vec![1, 2, 3]));
    // a pass height asked for sets the layers, with or without a standard's limit
    assert_eq!(auto_layout(false, 8.0, 10.0, 40.0, 0.0, None, Some(3.0)), Some(vec![1, 1, 1]));
    assert_eq!(auto_layout(false, 8.0, 10.0, 40.0, 0.0, None, None), None);
    assert_eq!(auto_layout(false, 8.0, 10.0, 40.0, 0.0, None, Some(0.0)), None);
    // SMAW's table gives no layer width, so no area per pass: the layers alone
    let smaw = pass_limits(Some("111"), None, false).unwrap();
    assert_eq!(auto_layout(false, 12.0, 30.0, 360.0, 0.0, Some(&smaw), None), Some(vec![1, 1, 1]));
    // never more layers than a layout may have
    assert_eq!(auto_layout(false, 1000.0, 10.0, 10000.0, 0.0, None, Some(1.0)).map(|l| l.len()), Some(MAX_LAYERS));
}

/// The section's area is the weld's volume over its length: for the V (t 12, gap 2, 30° each
/// side) g·h + h²·tan β, "Weld Bead Geometry" p. 35, 2·12 + 144·tan 30° = 107.138.
#[test]
fn the_section_s_area_is_the_groove_s() {
    let (_, _, weld) = vee();
    let (h, w, a) = section_size(&weld, &frame()).unwrap();
    let tan = 30f64.to_radians().det_tan();
    assert!((h - T).abs() < 1e-9 && (w - (GAP + 2.0 * T * tan)).abs() < 1e-9, "{h} {w}");
    assert!((a - (GAP * T + T * T * tan)).abs() < 1e-6, "{a}");
}
