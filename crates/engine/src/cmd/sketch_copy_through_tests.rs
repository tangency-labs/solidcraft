//! #28132: `copy_through` (mirror, and move or rotate with copy) finds each point's copy in a hash
//! map and makes its ids through a `SketchBatch`, instead of reading the point map from its front
//! for every point a copied curve uses and searching every id of the sketch for every new point
//! and curve. The code before is kept here as the reference: the new one must give the same
//! result, the same error and the same sketch after, bit for bit.

use super::*;
use std::cell::Cell;
use std::time::Instant;

thread_local! {
    static MAP_PROBES: Cell<usize> = const { Cell::new(0) };
    static ID_SCANS: Cell<usize> = const { Cell::new(0) };
}

/// Pairs of the point map read to find the copies of points.
pub(super) fn count_map_probes(pairs: usize) {
    MAP_PROBES.with(|c| c.set(c.get().saturating_add(pairs)));
}

/// Searches of every id the sketch holds.
pub(super) fn count_id_scan() {
    ID_SCANS.with(|c| c.set(c.get().saturating_add(1)));
}

/// The counts since the last call: (point-map pairs read, whole-sketch id searches).
fn take_counts() -> (usize, usize) {
    (MAP_PROBES.with(|c| c.replace(0)), ID_SCANS.with(|c| c.replace(0)))
}

/// `copy_through` before #28132, counted: each lookup of the point map reads its pairs from the
/// front up to the point's own (all of them when it has none), and each `Sketch::add_point` and
/// `Sketch::fresh` searches every id the sketch holds for the first id it tries.
fn copy_through_reference(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    f: &dyn Fn(Vec2) -> Vec2,
    flip: bool,
    keep: &dyn Fn(Vec2) -> bool,
    scale_r: f64,
) -> Result<(Vec<usize>, Vec<(usize, usize)>)> {
    let mut sources = cs.to_vec();
    let spline_ids: std::collections::BTreeSet<String> = cs
        .iter()
        .filter_map(|index| sk.curves.get(*index))
        .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
        .map(|curve| curve.id.clone())
        .collect();
    sources.extend(
        sk.curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| curve.spline_guide_owner().is_some_and(|parent| spline_ids.contains(parent)).then_some(index)),
    );
    let mut seen = std::collections::BTreeSet::new();
    sources.retain(|source| seen.insert(*source));
    if sk.curves.len().saturating_add(sources.len()) > solidcraft_sketch::limits::max_curves() {
        return Err(solidcraft_sketch::SketchError::TooLarge.into());
    }
    let pts = involved_points(sk, &sources, ps);
    let mut map: Vec<(usize, usize)> = Vec::new();
    for q in &pts {
        let pos = sk.point(*q).unwrap_or_default();
        let n = if keep(pos) {
            *q
        } else {
            count_id_scan();
            sk.add_point(f(pos), None)?
        };
        map.push((*q, n));
    }
    let m = |q: usize| {
        count_map_probes(map.iter().position(|x| x.0 == q).map_or(map.len(), |i| i + 1));
        map.iter().find(|x| x.0 == q).map(|x| x.1).unwrap_or(q)
    };
    let mut made = Vec::new();
    let mut clones = Vec::new();
    let mut curve_map = std::collections::BTreeMap::new();
    for c in &sources {
        let Some(cu) = sk.curves.get(*c).cloned() else { continue };
        let mut kind = cu.kind.clone();
        kind.map_points(&m);
        let helper_line = cu.spline_guide_owner().is_some();
        let (kind, prefix) = match cu.kind {
            CurveKind::Ellipse { r, .. } => {
                if let CurveKind::Ellipse { r: slot, .. } = &mut kind {
                    *slot = r * scale_r;
                }
                (kind, "e")
            }
            CurveKind::Spline { .. } => (kind, "s"),
            CurveKind::Conic { .. } => (kind, "n"),
            CurveKind::Line { a, b } => (CurveKind::Line { a: m(a), b: m(b) }, if helper_line { "h" } else { "l" }),
            CurveKind::Circle { c, r } => (CurveKind::Circle { c: m(c), r: r * scale_r }, "c"),
            CurveKind::Arc { c, a, b } => {
                if flip {
                    (CurveKind::Arc { c: m(c), a: m(b), b: m(a) }, "a")
                } else {
                    (CurveKind::Arc { c: m(c), a: m(a), b: m(b) }, "a")
                }
            }
        };
        count_id_scan();
        let id = sk.fresh(prefix)?;
        let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
        let clone = Curve {
            id,
            kind,
            construction: cu.construction,
            reversed: if flip { !cu.reversed } else { cu.reversed },
            link: None,
            centerline: false,
            fixed: false,
            infinite,
            spline_handle_of: cu.spline_handle_of,
            spline_control_polygon_of: cu.spline_control_polygon_of,
        };
        curve_map.insert(cu.id, clone.id.clone());
        clones.push(clone);
    }
    for clone in &mut clones {
        for owner in [&mut clone.spline_handle_of, &mut clone.spline_control_polygon_of] {
            *owner = owner.as_ref().and_then(|parent| curve_map.get(parent).cloned());
        }
        sk.curves.push(clone.clone());
        made.push(sk.curves.len() - 1);
    }
    Ok((made, map))
}

/// A fixed-seed xorshift generator, so every run draws the same sketches.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        self.next_u64().checked_rem(n as u64).map_or(0, |r| r as usize)
    }

    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn point(&mut self) -> Vec2 {
        Vec2::new(self.unit() * 100.0 - 50.0, self.unit() * 100.0 - 50.0)
    }

    /// An existing point now and then, so curves share points.
    fn shared(&mut self, sk: &Sketch) -> Option<usize> {
        (self.below(3) == 0).then(|| self.below(sk.points.len()))
    }
}

/// Lines (some sharing points), circles, arcs, ellipses, conics, fit splines with tangent
/// handles, control splines with their polygon and lone points, some construction, reversed or
/// infinite. Anything the sketch refuses is left out.
fn random_sketch(rng: &mut Rng, items: usize) -> Sketch {
    let mut sk = Sketch::new();
    for _ in 0..items {
        let (p, q) = (rng.point(), rng.point());
        match rng.below(8) {
            0 | 1 => {
                let a = rng.shared(&sk);
                let _ = sk.add_line(p, q, a, None, None);
            }
            2 => {
                let c = rng.shared(&sk);
                let _ = sk.add_circle(p, 0.5 + rng.unit() * 5.0, c, None);
            }
            3 => {
                let a = rng.shared(&sk);
                let _ = sk.add_arc(p, p + Vec2::new(3.0, 0.0), p + Vec2::new(0.0, 3.0), [None, a, None], None);
            }
            4 => {
                if let (Ok(c), Ok(m)) = (sk.add_point(p, None), sk.add_point(q, None)) {
                    let _ = sk.add_curve(CurveKind::Ellipse { c, m, r: 0.5 + rng.unit() * 4.0 }, None);
                }
            }
            5 => {
                if let (Ok(a), Ok(b), Ok(apex)) = (sk.add_point(p, None), sk.add_point(q, None), sk.add_point(rng.point(), None)) {
                    let _ = sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.2 + rng.unit() * 0.6 }, None);
                }
            }
            6 => {
                let control = rng.below(2) == 0;
                let pts: Vec<usize> =
                    (0..4).filter_map(|i| sk.add_point(p + Vec2::new(f64::from(i) * 4.0, rng.unit() * 6.0 - 3.0), None).ok()).collect();
                let spline = CurveKind::Spline { pts, control, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
                if let Ok(spline) = sk.add_curve(spline, None) {
                    let _ = if control { sk.add_spline_control_polygon(spline).map(|_| ()) } else { sk.add_spline_handles(spline) };
                }
            }
            _ => {
                let _ = sk.add_point(p, None);
            }
        }
        let last = sk.curves.len().checked_sub(1);
        if let Some(last) = last
            && rng.below(4) == 0
        {
            let (construction, reversed, infinite) = (rng.below(2) == 0, rng.below(2) == 0, rng.below(2) == 0);
            if let Some(curve) = sk.curves.get_mut(last) {
                curve.construction = construction;
                curve.reversed = reversed;
                curve.infinite = infinite && matches!(curve.kind, CurveKind::Line { .. });
            }
        }
    }
    sk
}

/// Curves and points picked at random: repeats, and an index past the end now and then.
fn random_pick(rng: &mut Rng, len: usize, chance: usize) -> Vec<usize> {
    let mut picked: Vec<usize> = (0..len).filter(|_| rng.below(chance) == 0).collect();
    if let Some(&first) = picked.first()
        && rng.below(3) == 0
    {
        picked.push(first);
    }
    if rng.below(5) == 0 {
        picked.push(len + rng.below(3));
    }
    picked
}

/// A reflection across the line through `a` along the unit `u`, as `mirror` makes it.
fn reflection(a: Vec2, u: Vec2) -> impl Fn(Vec2) -> Vec2 {
    move |q: Vec2| {
        let foot = a + u * (q - a).dot(u);
        foot * 2.0 - q
    }
}

/// Whether a point lies on that line, as `mirror` keeps it.
fn on_line(a: Vec2, u: Vec2) -> impl Fn(Vec2) -> bool {
    move |q: Vec2| u.cross(q - a).abs() < TOL * 10.0
}

/// The old and the new code from the same sketch: the same result or error, and the same sketch
/// after (its points, curves, ids and id counters), compared as text so that equal bits match.
fn assert_same(sk: &Sketch, cs: &[usize], ps: &[usize], f: &dyn Fn(Vec2) -> Vec2, flip: bool, keep: &dyn Fn(Vec2) -> bool, scale_r: f64, what: &str) {
    let mut old = sk.clone();
    let mut new = sk.clone();
    let before = copy_through_reference(&mut old, cs, ps, f, flip, keep, scale_r);
    let after = copy_through(&mut new, cs, ps, f, flip, keep, scale_r);
    assert_eq!(format!("{after:?}"), format!("{before:?}"), "{what}: the result");
    assert_eq!(format!("{new:?}"), format!("{old:?}"), "{what}: the sketch after");
}

/// An open chain of `n` lines end to end, made in a batch so a large one is quick to make.
fn chain(n: usize) -> Sketch {
    let mut sk = Sketch::new();
    let mut batch = sk.batch();
    let mut a = batch.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    for i in 1..=n {
        let x = i as f64;
        let b = batch.add_point(Vec2::new(x, (x * 0.7).sin()), None).unwrap();
        batch.add_curve(CurveKind::Line { a, b }, None).unwrap();
        a = b;
    }
    drop(batch);
    sk
}

#[test]
fn random_mirrors_and_copies_match_the_old_code() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..150 {
        let items = 3 + rng.below(40);
        let sk = random_sketch(&mut rng, items);
        let cs = random_pick(&mut rng, sk.curves.len(), 2);
        let ps = random_pick(&mut rng, sk.points.len(), 6);
        // A mirror line through a point of the sketch, so that point stays where it is.
        let a = sk.point(rng.below(sk.points.len())).unwrap_or_default();
        let turn = rng.unit() * std::f64::consts::TAU;
        let u = Vec2::new(turn.cos(), turn.sin());
        assert_same(&sk, &cs, &ps, &reflection(a, u), true, &on_line(a, u), 1.0, &format!("round {round}: mirror"));
        let t = rng.point();
        assert_same(&sk, &cs, &ps, &|q: Vec2| q + t, false, &|_| false, 1.0, &format!("round {round}: copy"));
        let (s, c) = turn.sin_cos();
        let scale = 0.5 + rng.unit() * 2.0;
        let turned = |q: Vec2| Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c) * scale;
        assert_same(&sk, &cs, &ps, &turned, false, &|q: Vec2| q.x > 0.0, scale, &format!("round {round}: turned, half kept"));
    }
}

#[test]
fn edge_cases_match_the_old_code() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let sk = random_sketch(&mut rng, 30);
    let all_curves: Vec<usize> = (0..sk.curves.len()).collect();
    let all_points: Vec<usize> = (0..sk.points.len()).collect();
    let shift = |q: Vec2| q + Vec2::new(7.0, -3.0);
    assert_same(&sk, &[], &[], &shift, false, &|_| false, 1.0, "nothing picked");
    assert_same(&sk, &all_curves, &all_points, &shift, false, &|_| true, 1.0, "every point kept");
    assert_same(&sk, &[0, 0, 1, 1, 0], &[2, 2, 9999], &shift, true, &|_| false, 1.0, "repeats and a point past the end");
    assert_same(&sk, &[usize::MAX], &[usize::MAX], &shift, false, &|_| false, 1.0, "only indices past the end");
    // Copies the sketch refuses: not a number, infinite, far past its largest coordinate, and
    // some refused part way through, after other points were added.
    assert_same(&sk, &all_curves, &[], &|_| Vec2::new(f64::NAN, 0.0), false, &|_| false, 1.0, "not a number");
    assert_same(&sk, &all_curves, &[], &|_| Vec2::new(f64::INFINITY, f64::NEG_INFINITY), false, &|_| false, 1.0, "infinite");
    assert_same(&sk, &all_curves, &[], &|q: Vec2| q * 1e300, false, &|_| false, 1.0, "huge");
    assert_same(&sk, &all_curves, &[], &|q: Vec2| if q.x > 0.0 { q * 1e12 } else { q }, false, &|_| false, 1.0, "refused part way");
    // Radii scaled to what no sketch would take: copied as they come, by both.
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300] {
        assert_same(&sk, &all_curves, &[], &shift, false, &|_| false, scale, &format!("radius scale {scale}"));
    }
    // A point exactly at the mirror's tolerance and one just inside it.
    let mut near = Sketch::new();
    let at = near.add_point(Vec2::new(3.0, TOL * 10.0), None).unwrap();
    let inside = near.add_point(Vec2::new(4.0, TOL * 9.0), None).unwrap();
    near.add_line_pts(at, inside, None).unwrap();
    let axis = (Vec2::ZERO, Vec2::new(1.0, 0.0));
    assert_same(&near, &[0], &[], &reflection(axis.0, axis.1), true, &on_line(axis.0, axis.1), 1.0, "at the mirror's tolerance");
}

/// Ids already taken past the sketch's counters (named by hand) make each new id try the next
/// number: the same ids, from the batch's index as from searching the sketch.
#[test]
fn ids_taken_ahead_of_the_counters_match_the_old_code() {
    let mut sk = Sketch::new();
    let named: Vec<usize> = (1..=6).map(|i| sk.add_point(Vec2::new(f64::from(i), 1.0), Some(&format!("p{i}"))).unwrap()).collect();
    sk.add_line_pts(named[0], named[1], Some("l1")).unwrap();
    sk.add_line_pts(named[1], named[2], Some("l2")).unwrap();
    sk.add_line_pts(named[2], named[3], Some("h1")).unwrap();
    sk.add_circle(Vec2::new(9.0, 9.0), 2.0, Some(named[4]), Some("c1")).unwrap();
    sk.add_arc(Vec2::new(-9.0, 9.0), Vec2::new(-6.0, 9.0), Vec2::new(-9.0, 12.0), [None, None, None], Some("a2")).unwrap();
    // Taken by other kinds of entity: a point named like a curve and the other way round.
    sk.add_point(Vec2::new(20.0, 20.0), Some("l3")).unwrap();
    sk.add_line(Vec2::new(30.0, 0.0), Vec2::new(31.0, 1.0), None, None, Some("p7")).unwrap();
    let all: Vec<usize> = (0..sk.curves.len()).collect();
    let shift = |q: Vec2| q + Vec2::new(0.0, 50.0);
    assert_same(&sk, &all, &[named[5]], &shift, false, &|_| false, 1.0, "taken ids");
    assert_same(&sk, &all, &[named[5]], &reflection(Vec2::ZERO, Vec2::new(0.0, 1.0)), true, &|_| false, 1.0, "taken ids, mirrored");
}

/// A sketch at its point limit refuses the copy part way through, with the same error and the
/// same points added before it.
#[test]
fn the_point_limit_stops_both_at_the_same_point() {
    let mut sk = chain(3);
    {
        let mut batch = sk.batch();
        while batch.sketch().points.len() + 2 < solidcraft_sketch::limits::max_points() {
            batch.add_point(Vec2::new(-5.0, -5.0), None).unwrap();
        }
    }
    let cs = [0, 1, 2];
    assert_same(&sk, &cs, &[], &|q: Vec2| q + Vec2::new(0.0, 9.0), false, &|_| false, 1.0, "point limit");
    let mut new = sk.clone();
    let err = copy_through(&mut new, &cs, &[], &|q: Vec2| q + Vec2::new(0.0, 9.0), false, &|_| false, 1.0).unwrap_err();
    assert!(err.to_string().contains("sketch is too large"), "{err}");
}

/// Spline guides follow their spline: a picked spline brings its tangent handles or control
/// polygon, and each copied guide names the copied spline.
#[test]
fn spline_guides_are_copied_with_their_spline_as_before() {
    let mut sk = Sketch::new();
    let fit: Vec<usize> = (0..4).map(|i| sk.add_point(Vec2::new(f64::from(i) * 5.0, f64::from(i % 2)), None).unwrap()).collect();
    let fit_spline =
        sk.add_curve(CurveKind::Spline { pts: fit, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_spline_handles(fit_spline).unwrap();
    let control: Vec<usize> = (0..4).map(|i| sk.add_point(Vec2::new(f64::from(i) * 5.0, 10.0 + f64::from(i % 2)), None).unwrap()).collect();
    let control_spline =
        sk.add_curve(CurveKind::Spline { pts: control, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_spline_control_polygon(control_spline).unwrap();
    assert!(sk.curves.iter().any(|c| c.spline_handle_of.is_some()) && sk.curves.iter().any(|c| c.spline_control_polygon_of.is_some()));
    let a = Vec2::new(0.0, -5.0);
    let u = Vec2::new(1.0, 0.0);
    assert_same(&sk, &[fit_spline, control_spline], &[], &reflection(a, u), true, &on_line(a, u), 1.0, "splines with guides");
    let mut new = sk.clone();
    let (made, _) = copy_through(&mut new, &[fit_spline, control_spline], &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
    let copied: Vec<&str> = made.iter().filter_map(|&c| new.curves.get(c)).map(|c| c.id.as_str()).collect();
    for c in made.iter().filter_map(|&c| new.curves.get(c)) {
        if let Some(owner) = c.spline_guide_owner() {
            assert!(copied.contains(&owner), "{} names {owner}, not a copy", c.id);
        }
    }
}

/// The counts the change is for: the copy of a chain of lines reads one point-map pair per point
/// a curve uses (four per line) instead of the map from its front, and indexes the sketch's ids
/// once instead of searching them for every new point and curve.
#[test]
fn a_chain_is_copied_with_one_lookup_per_point_and_one_id_index() {
    let n = 300;
    let sk = chain(n);
    let cs: Vec<usize> = (0..n).collect();
    let shift = |q: Vec2| q + Vec2::new(0.0, 1000.0);
    take_counts();
    let mut old = sk.clone();
    copy_through_reference(&mut old, &cs, &[], &shift, false, &|_| false, 1.0).unwrap();
    let before = take_counts();
    let mut new = sk.clone();
    copy_through(&mut new, &cs, &[], &shift, false, &|_| false, 1.0).unwrap();
    let after = take_counts();
    assert_eq!(format!("{new:?}"), format!("{old:?}"));
    assert_eq!(before, (2 * n * n + 4 * n, 2 * n + 1), "before: map pairs read, whole-sketch id searches");
    assert_eq!(after, (4 * n, 1), "after: map pairs read, whole-sketch id searches");
    assert!(after.0 * 100 <= before.0 && after.1 * 100 <= before.1, "{before:?} → {after:?}");
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib cmd::sketch_modify::copy_through_tests -- --ignored --nocapture"]
fn bench_copy_through_counts() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [250, 1000, 4000] {
        let sk = chain(n);
        let cs: Vec<usize> = (0..n).collect();
        let (a, u) = (Vec2::new(0.0, -100.0), Vec2::new(1.0, 0.0));
        take_counts();
        let mut old = sk.clone();
        let start = Instant::now();
        copy_through_reference(&mut old, &cs, &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
        let (old_time, before) = (start.elapsed(), take_counts());
        let mut new = sk.clone();
        let start = Instant::now();
        copy_through(&mut new, &cs, &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
        let (new_time, after) = (start.elapsed(), take_counts());
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
        let ratio = |b: usize, a: usize| b as f64 / a.max(1) as f64;
        println!("| mirror {n} lines: point-map pairs read | {} | {} | {:.0}x |", before.0, after.0, ratio(before.0, after.0));
        println!("| mirror {n} lines: whole-sketch id searches | {} | {} | {:.0}x |", before.1, after.1, ratio(before.1, after.1));
        let secs = |b: std::time::Duration, a: std::time::Duration| b.as_secs_f64() / a.as_secs_f64().max(1e-9);
        println!("| mirror {n} lines: time (indicative) | {old_time:?} | {new_time:?} | {:.1}x |", secs(old_time, new_time));
    }
}
