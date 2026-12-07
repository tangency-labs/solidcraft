//! Pairs of bodies held still between two checks are answered as they were last measured (#28207):
//! the same answers, errors and work as measuring every pair at every check, the old way, kept
//! below as the reference.
use std::cell::Cell;
use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Mat, apply_point};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};

use super::{ContactGeometry, MEASURED, Member, MemberKey, OUT_OF_COLLISION_WORK, limit, member_pair};
use crate::{Result, Session};

thread_local! {
    /// Pairs the reference measured with `mesh_overlap`.
    static REF_MEASURED: Cell<usize> = const { Cell::new(0) };
}

// ---- The old check, as it was before #28207 ----

fn old_placed(g: &ContactGeometry, s: &Session) -> Result<Vec<Mesh>> {
    g.bodies
        .iter()
        .map(|body| {
            let frame = ContactGeometry::frame(body, s)?;
            let positions = body.mesh.positions.iter().map(|p| apply_point(&frame, *p)).collect();
            Ok(Mesh { positions, triangles: body.mesh.triangles.clone(), ..Mesh::default() })
        })
        .collect()
}

fn old_hits(g: &ContactGeometry, s: &Session, work: &mut usize, budget: usize, all: bool) -> Result<Vec<(Member, Member, f64)>> {
    let mut out: Vec<(Member, Member, f64)> = Vec::new();
    let mut found: BTreeSet<(MemberKey, MemberKey)> = BTreeSet::new();
    let meshes = old_placed(g, s)?;
    let boxes: Vec<Aabb3> = meshes.iter().map(Mesh::bounds).collect();
    for (i, (_, _, oa, ob)) in g.pairs.iter().enumerate() {
        let key = member_pair(&oa.0, &ob.0);
        if found.contains(&key) {
            continue;
        }
        if let Some(depth) = old_depth(g, i, &meshes, &boxes, work, budget)? {
            found.insert(key);
            out.push((oa.clone(), ob.clone(), depth));
            if !all {
                break;
            }
        }
    }
    Ok(out)
}

fn old_depths(g: &ContactGeometry, s: &Session, work: &mut usize, budget: usize) -> Result<Vec<f64>> {
    let meshes = old_placed(g, s)?;
    let boxes: Vec<Aabb3> = meshes.iter().map(Mesh::bounds).collect();
    (0..g.pairs.len()).map(|i| Ok(old_depth(g, i, &meshes, &boxes, work, budget)?.unwrap_or(0.0))).collect()
}

fn old_depth(g: &ContactGeometry, i: usize, meshes: &[Mesh], boxes: &[Aabb3], work: &mut usize, budget: usize) -> Result<Option<f64>> {
    let Some((a, b, _, _)) = g.pairs.get(i) else { return Err(limit("invalid contact geometry pair")) };
    let (Some(ma), Some(mb), Some(ba), Some(bb)) = (meshes.get(*a), meshes.get(*b), g.bodies.get(*a), g.bodies.get(*b)) else {
        return Err(limit("invalid contact geometry pair"));
    };
    let (Some(aabb), Some(bbb)) = (boxes.get(*a), boxes.get(*b)) else {
        return Err(limit("invalid contact geometry pair"));
    };
    let tol = 1e-4 * ba.size.max(bb.size).max(1.0);
    if aabb.max.x < bbb.min.x + tol
        || bbb.max.x < aabb.min.x + tol
        || aabb.max.y < bbb.min.y + tol
        || bbb.max.y < aabb.min.y + tol
        || aabb.max.z < bbb.min.z + tol
        || bbb.max.z < aabb.min.z + tol
    {
        return Ok(None);
    }
    let cost = ma
        .positions
        .len()
        .saturating_add(ma.triangles.len().saturating_mul(7))
        .saturating_mul(mb.triangles.len())
        .saturating_add(mb.positions.len().saturating_add(mb.triangles.len().saturating_mul(7)).saturating_mul(ma.triangles.len()));
    *work = work.saturating_add(cost);
    if *work > budget {
        return Err(limit(OUT_OF_COLLISION_WORK));
    }
    REF_MEASURED.with(|c| c.set(c.get() + 1));
    Ok(super::super::mesh_overlap(ma, mb, tol))
}

// ---- Helpers ----

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap()
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

/// A component of its own called `name`, with the box from `lo` to `hi` in it.
fn part(s: &mut Session, name: &str, lo: [f64; 3], hi: [f64; 3]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": name}));
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": lo}));
}

/// A plate with a post and a stop standing 5 deep in it, all three held still, and a block on a
/// slider along x 2 above the plate, beside neither: driven to between -35 and -15 it passes
/// through the post, to between 25 and 45 through the stop. All four are in one contact set, and
/// contact sets are off, so a drive goes where it is told. The geometry is made before that.
fn rig() -> (Session, ContactGeometry) {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], [100.0, 40.0, 10.0]);
    part(&mut s, "Post", [10.0, 10.0, 5.0], [20.0, 20.0, 25.0]);
    part(&mut s, "Stop", [70.0, 10.0, 5.0], [80.0, 20.0, 25.0]);
    for name in ["Base", "Post", "Stop"] {
        let o = occurrence(&s, name);
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
    }
    part(&mut s, "Slider", [35.0, 12.0, 12.0], [45.0, 22.0, 22.0]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slider", "at": at, "name": "Joint"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Base", "Post", "Stop", "Slider"]}));
    let g = ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    (s, g)
}

fn drive(s: &mut Session, value: f64) {
    run(s, "joint.drive", json!({"joint": "Joint", "value": value}));
}

fn measured() -> usize {
    MEASURED.with(Cell::get)
}

fn ref_measured() -> usize {
    REF_MEASURED.with(Cell::get)
}

/// Each body's mesh placed by `frames`, and its box, as the check places them.
fn place(g: &ContactGeometry, frames: &[Mat]) -> (Vec<Mesh>, Vec<Aabb3>) {
    let meshes: Vec<Mesh> = g
        .bodies
        .iter()
        .zip(frames)
        .map(|(b, f)| Mesh {
            positions: b.mesh.positions.iter().map(|p| apply_point(f, *p)).collect(),
            triangles: b.mesh.triangles.clone(),
            ..Mesh::default()
        })
        .collect();
    let boxes = meshes.iter().map(Mesh::bounds).collect();
    (meshes, boxes)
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

fn hit_bits(r: Result<Vec<(Member, Member, f64)>>) -> Result<Vec<Hit>> {
    r.map(|v| v.into_iter().map(|(a, b, d)| (a, b, d.to_bits())).collect())
}

fn depth_bits(r: Result<Vec<f64>>) -> Result<Vec<u64>> {
    r.map(|v| v.into_iter().map(f64::to_bits).collect())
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
/// work as the old one did, while the pairs held still are measured once.
#[test]
fn checks_on_random_drives_answer_as_the_old_check_did() {
    let (mut s, g) = rig();
    let mut rng = Lcg(28_207);
    let mut value = 0.0;
    let (mut errors, mut hits_found) = (0, 0);
    for step in 0..80 {
        if !rng.draw().is_multiple_of(3) {
            value = (rng.draw() % 851) as f64 / 10.0 - 40.0;
        }
        drive(&mut s, value);
        // Placing: the same frames and meshes.
        let (frames, meshes) = g.placed(&s).unwrap();
        assert_eq!(frames, g.frames(&s).unwrap());
        let old = old_placed(&g, &s).unwrap();
        for (x, y) in meshes.iter().zip(&old) {
            let bits = |m: &Mesh| m.positions.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<_>>();
            assert_eq!(bits(x), bits(y), "step {step}");
            assert_eq!(x.triangles, y.triangles, "step {step}");
        }
        let budget = match rng.draw() % 3 {
            0 => usize::MAX,
            1 => super::MAX_WORK,
            _ => (rng.draw() % 12_000) as usize,
        };
        let start = (rng.draw() % 3_000) as usize;
        let all = rng.draw().is_multiple_of(2);
        let (mut new_work, mut old_work) = (start, start);
        let new = hit_bits(g.hits(&s, &mut new_work, budget, all));
        let old = hit_bits(old_hits(&g, &s, &mut old_work, budget, all));
        same(&new, &old, &format!("hits at step {step}, {value}, budget {budget}"));
        assert_eq!(new_work, old_work, "hits work at step {step}");
        errors += usize::from(new.is_err());
        hits_found += new.as_ref().map_or(0, Vec::len);
        let (mut new_work, mut old_work) = (start, start);
        let new = depth_bits(g.depths(&s, &mut new_work, budget));
        let old = depth_bits(old_depths(&g, &s, &mut old_work, budget));
        same(&new, &old, &format!("depths at step {step}, {value}, budget {budget}"));
        assert_eq!(new_work, old_work, "depths work at step {step}");
    }
    // The draw ran budgets out and found pairs passing into each other.
    assert!(errors > 0 && hits_found > 0, "{errors} errors, {hits_found} hits");
    assert!(measured() < ref_measured(), "{} against {}", measured(), ref_measured());
}

/// Frames the same to the bit are answered from the last measure; any other frame, a NaN where
/// placing does not read it, a -0 for a 0, a move to 1e300, to ±inf or to NaN, is measured anew,
/// and every answer and its work is the old one's.
#[test]
fn only_frames_the_same_to_the_bit_reuse_a_measure() {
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
    // Placing reads no fourth column: the same meshes from other frames.
    let unread_nan = clean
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
        ("NaN unread", unread_nan.clone(), false),
        ("NaN unread again", unread_nan, true),
        ("clean once more", clean.clone(), false),
        ("-0", with(post, &|m: &mut Mat| m[0][1] = if m[0][1].to_bits() == 0 { -0.0 } else { m[0][1] }), false),
        ("1e300", with(post, &|m: &mut Mat| m[3][0] += 1e300), false),
        ("+inf", with(post, &|m: &mut Mat| m[3][2] = f64::INFINITY), false),
        ("-inf", with(post, &|m: &mut Mat| m[3][1] = f64::NEG_INFINITY), false),
        ("NaN", with(post, &|m: &mut Mat| m[3][0] = f64::NAN), false),
        ("NaN again", with(post, &|m: &mut Mat| m[3][0] = f64::NAN), false),
    ];
    for (what, frames, reused) in cases {
        let (meshes, boxes) = place(&g, &frames);
        let (before, ref_before) = (measured(), ref_measured());
        for i in 0..g.pairs.len() {
            let (mut new_work, mut old_work) = (0, 0);
            let new = g.depth(i, &frames, &meshes, &boxes, &mut new_work, usize::MAX).map(|d| d.map(f64::to_bits));
            let old = old_depth(&g, i, &meshes, &boxes, &mut old_work, usize::MAX).map(|d| d.map(f64::to_bits));
            same(&new, &old, &format!("{what}: pair {i}"));
            assert_eq!(new_work, old_work, "{what}: pair {i}");
        }
        let (new, old) = (measured() - before, ref_measured() - ref_before);
        if reused {
            assert_eq!(new, 0, "{what}: measured again");
        } else if what.starts_with("clean") || what.starts_with("NaN unread") {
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

/// A budget that runs out at a pair held still runs out there as before, though the pair is not
/// measured again: its work is counted all the same.
#[test]
fn a_still_pair_counts_its_work_against_the_budget() {
    let (s, g) = rig();
    let (mut work, mut old_work) = (0, 0);
    g.hits(&s, &mut work, usize::MAX, true).unwrap();
    old_hits(&g, &s, &mut old_work, usize::MAX, true).unwrap();
    assert!(work > 0 && work == old_work);
    let before = measured();
    for budget in [work - 1, work, work / 2] {
        let (mut new_work, mut old_work) = (0, 0);
        let new = hit_bits(g.hits(&s, &mut new_work, budget, true));
        let old = hit_bits(old_hits(&g, &s, &mut old_work, budget, true));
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
    same(&depth_bits(taken.depths(&s, &mut new_work, usize::MAX)), &depth_bits(old_depths(&taken, &s, &mut old_work, usize::MAX)), "one pair");
    assert_eq!(new_work, old_work);
}

/// The count the change exists for: a slider driven 40 times beside a plate with a post and a stop
/// in it measures the two pairs held still once, not 40 times.
#[test]
fn still_pairs_are_measured_once_over_a_drive() {
    let (mut s, g) = rig();
    let steps: u32 = 40;
    for k in 0..steps {
        drive(&mut s, f64::from(k) * 0.25);
        let (mut new_work, mut old_work) = (0, 0);
        let new = hit_bits(g.hits(&s, &mut new_work, usize::MAX, true));
        let old = hit_bits(old_hits(&g, &s, &mut old_work, usize::MAX, true));
        same(&new, &old, &format!("step {k}"));
        assert_eq!(new_work, old_work);
        assert_eq!(new.map(|h| h.len()).ok(), Some(2), "step {k}: the post and the stop in the plate");
    }
    assert_eq!(ref_measured(), 2 * steps as usize);
    assert_eq!(measured(), 2);
    assert!(measured() * 10 <= ref_measured());
}

// ---- Bench ----

/// `cargo test -p solidcraft-engine --lib cmd::motion::contact_sweep::still_pairs_tests -- --ignored --nocapture`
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
            drive(&mut s, v);
            let t = std::time::Instant::now();
            let old = hit_bits(old_hits(&g, &s, &mut 0, usize::MAX, true));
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
