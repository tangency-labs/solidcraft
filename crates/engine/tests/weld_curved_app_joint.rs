//! A fillet all around a joint of several parts, built
//! the way the app builds it (`solidcraft_doc::weld_build`) with the curved builder switched on,
//! against the same roots built straight with [`fillet_sewn`] and `trimmed`; and the triangle
//! builder still there with it off.
//!
//! Every line of the Test_Frame report starts with APP. That one runs with:
//! `cargo test -p solidcraft-engine --test weld_curved_app_joint -- --ignored --nocapture`
//! (the model from TEST_FRAME).

use std::time::Instant;

use solidcraft_doc::weld::{WeldPick, WeldSettings};
use solidcraft_doc::weld_build::{WeldEdit, build_weld_with, curved_joint_ends, curved_joint_roots, fillet_joint_roots};
use solidcraft_doc::weld_contact::Root;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;
use solidcraft_weld_curved::{Cover, Ends, Finish, Joint, Size, fillet_sewn, fillet_sewn_ended};

/// The longest (seconds) a joint's beads may take to be shown.
const SLOW: f64 = 12.0;

/// What the triangle builder took for the upper joint, concave a3 h1, in Run 27 (seconds).
const RUN_27: f64 = 2354.0;

fn edge_pick(part: &str, edge: usize, at: [f64; 3]) -> WeldPick {
    WeldPick { point: None, edge: Some(at), face: None, body: Some(part.into()), index: Some(edge), name: None, from_edges: None, source: None }
}

fn fillet_around(size: &[(&str, f64)], face: &str, line: Vec<WeldPick>) -> WeldSettings {
    WeldSettings {
        weld_type: "fillet".into(),
        size: size.iter().map(|(k, v)| ((*k).into(), *v)).collect(),
        face: face.into(),
        all_around: true,
        picks: [("line".into(), line)].into_iter().collect(),
        ..WeldSettings::default()
    }
}

/// The solids' volumes, smallest first.
fn volumes(bodies: &[Body]) -> Vec<f64> {
    let mut out: Vec<f64> = bodies.iter().map(|b| b.volume_at(1e-6).expect("a solid has a volume")).collect();
    out.sort_by(f64::total_cmp);
    out
}

fn same(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6 * x.abs().max(1.0))
}

/// The beads along `roots` from the builder itself, as sewn and as cut.
fn straight(parts: &[(&str, &Body)], roots: &[Root], size: Size, s: &WeldSettings) -> (Vec<Body>, Vec<Body>) {
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    let joined: Vec<(&Root, Ends)> = roots.iter().zip(curved_joint_ends(s, parts, roots)).collect();
    let made = solidcraft_kernel::map_on_threads(&joined, usize::MAX, |(r, ends)| {
        let others: Vec<&Cover> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
        let joint =
            Joint { wall: parts[r.rest].1, wall_face: r.wall, edge: r.edge, seat: parts[r.below].1, seat_face: r.support_face, others: &others };
        let sewn = fillet_sewn_ended(&joint, size, ends).ok()?;
        let cut = sewn.trimmed(&others).bodies;
        Some((sewn.bead.bodies, cut))
    });
    let (mut sewn, mut cut) = (Vec::new(), Vec::new());
    for (s, c) in made.into_iter().flatten().flatten() {
        sewn.extend(s);
        cut.extend(c);
    }
    (sewn, cut)
}

/// How far the bodies reach: the least and greatest x, y and z.
fn reach(bodies: &[Body]) -> [f64; 6] {
    let mut out = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for b in bodies {
        let bb = b.exact_bounds().expect("a solid has bounds");
        for (k, (lo, hi)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
            out[k] = out[k].min(lo);
            out[k + 3] = out[k + 3].max(hi);
        }
    }
    out
}

#[test]
fn two_posts_on_a_plate_take_curved_beads_only_with_the_switch_on() {
    let block = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(lo.into(), hi.into()).unwrap();
    let plate = block([-60.0, -40.0, -8.0], [60.0, 40.0, 0.0]);
    let posts = [block([-40.0, -10.0, 0.0], [-20.0, 10.0, 40.0]), block([20.0, -10.0, 0.0], [40.0, 10.0, 40.0])];
    let parts = [("one", &posts[0]), ("two", &posts[1]), ("plate", &plate)];
    // one edge of each post's foot: all around takes the other three
    let foot = |post: &Body| {
        (0..post.edge_count())
            .find_map(|e| {
                let curve = post.edge_curve(e)?;
                let [a, b] = curve.interval();
                let (p, m, q) = (curve.point(a)?, curve.point(0.5 * (a + b))?, curve.point(b)?);
                (p.z.abs() < 1e-9 && q.z.abs() < 1e-9).then_some((e, [m.x, m.y, m.z]))
            })
            .unwrap()
    };
    let line: Vec<WeldPick> = parts
        .iter()
        .take(2)
        .map(|(name, post)| {
            let (e, at) = foot(post);
            edge_pick(name, e, at)
        })
        .collect();
    // unequal legs: 3 up the posts and 5 along the plate, as the Weld panel draws z1 and z2
    let s = fillet_around(&[("z1", 3.0), ("z2", 5.0)], "flat", line);

    let roots = curved_joint_roots(&s, &parts).expect("the joint is one for the curved builder");
    assert_eq!(roots.len(), 8, "four roots round each post");
    let on = build_weld_with(&s, &parts, true).unwrap();
    let (_, cut) = straight(&parts, &roots, Size { legs: [3.0, 5.0], finish: Finish::Flat }, &s);
    // each bead: a triangle of 3 by 5 along 20 mm; the app joins the beads that touch (item 18),
    // which leaves their volume as it is
    let total = |bodies: &[Body]| volumes(bodies).iter().sum::<f64>();
    // and goes round each post's four corners (W143): a quarter of a cone 5 out and 3 high each, but
    // for its tip: 0.1 mm down the face the cone is cut straight across, t out, and from there the
    // face runs to the quarter circle on the plate. With v from 0 at that cut to 1 on the plate, a
    // level section is (1 - v)^2 t^2 / 2 + 2 v (1 - v) 5 t (2 / pi) + v^2 25 pi / 4, over the height
    // below the cut; the flat tip above it is a pyramid on t^2 / 2
    let pi = std::f64::consts::PI;
    let part = 0.1 / 34.0_f64.sqrt();
    let (t, below) = (5.0 * part, 3.0 * (1.0 - part));
    let corners = 8.0 * (below * (t * t / 6.0 + 10.0 * t / (3.0 * pi) + 25.0 * pi / 12.0) + t * t * (3.0 - below) / 6.0);
    assert!((total(&on.bodies) - total(&cut) - corners).abs() < 0.02, "{:?} from the app, {:?} from the builder", volumes(&on.bodies), volumes(&cut));
    assert!((total(&cut) - 8.0 * 150.0).abs() < 8e-3 && cut.len() == 8, "{:?}", volumes(&cut));
    assert!((1..=8).contains(&on.bodies.len()), "{} bodies", on.bodies.len());

    // off: the playground's own beads, one ring round each post (both in one body), the plate found
    // under the edges picked, its legs the same way round
    let off = build_weld_with(&s, &parts, false).unwrap();
    let rings: usize = off.bodies.iter().map(|b| b.lumps().unwrap().len()).sum();
    assert_eq!(rings, 2, "one ring round each post");
    let (a, b) = (reach(&on.bodies), reach(&off.bodies));
    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.05), "{a:?} on, {b:?} off");

    // in the weld editor: the beads before their cuts first, then the same beads as without it
    let task = WeldEdit::with_curved(true).next_task();
    let (shown, notes) = task.draft_beads(&s, &parts).expect("beads to show at once");
    assert_eq!((shown.len(), notes.len()), (16, 1));
    assert!(same(&volumes(&task.build(&s, &parts).unwrap().bodies), &volumes(&on.bodies)));
}

fn body_names(records: &serde_json::Value, n: usize) -> Vec<String> {
    fn find(v: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
        match v {
            serde_json::Value::Object(m) => m.get("model_bodies").and_then(|x| x.as_array()).or_else(|| m.values().find_map(find)),
            serde_json::Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let mut out: Vec<String> = (0..n).map(|i| format!("body{i}")).collect();
    for e in find(records).into_iter().flatten() {
        if let (Some(i), Some(name)) = (e["body"].as_u64(), e["name"].as_str())
            && (i as usize) < n
        {
            out[i as usize] = name.to_owned();
        }
    }
    out
}

/// Test_Frame's bodies and their names.
fn frame() -> (Vec<String>, Vec<Body>) {
    let path = std::env::var("TEST_FRAME").expect("TEST_FRAME names the model");
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).expect("the model reads");
    let model = file.model.or(file.stale).expect("the model has geometry");
    let names = body_names(&model.records, model.bodies.len());
    (names, model.bodies.to_vec())
}

/// The upper joint's edges as picks: every root the other probes weld, and his clicks, the
/// longest root of each member that stands on another.
fn upper_picks(parts: &[(&str, &Body)]) -> (Vec<WeldPick>, Vec<WeldPick>) {
    // the seven members the other probes weld: brace 17, post 12, rails 9 and 10, then 15, 16, 18
    let stock = |n: usize| if (11..=14).contains(&n) { ("Round Tube 38x1", n - 10) } else { ("Rect Tube 40x40x3", n) };
    let member = |n: usize| {
        let (stock, k) = stock(n);
        let name = if k == 1 { stock.to_owned() } else { format!("{stock} ({k})") };
        *parts.iter().find(|p| p.0 == name).expect("a Test_Frame member")
    };
    let seven: Vec<(&str, &Body)> = [17, 12, 9, 10, 15, 16, 18].map(member).to_vec();
    let known = fillet_joint_roots(&seven, [80.5, -137.18, 420.0], 85.0);
    assert!(!known.is_empty(), "no roots at the upper joint");
    let every: Vec<WeldPick> = known.iter().map(|r| edge_pick(seven[r.rest].0, r.edge, r.out.0)).collect();
    let long = |r: &Root| {
        let curve = seven[r.rest].1.edge_curve(r.edge).expect("a root has a curve");
        let [a, b] = curve.interval();
        let points: Vec<_> = (0..=16).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 16.0)).collect();
        points.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>()
    };
    let mut clicks = Vec::new();
    for (k, (name, _)) in seven.iter().enumerate() {
        if let Some(r) = known.iter().filter(|r| r.rest == k).max_by(|a, b| long(a).total_cmp(&long(b))) {
            clicks.push(edge_pick(name, r.edge, r.out.0));
        }
    }
    (every, clicks)
}

/// The whole frame's points on each other's faces, told by formula, beside the kernel's answers:
/// every one the formula gives is the kernel's, and it gives most of them.
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_faces_told_by_formula_are_the_kernels() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (asked, told, wrong) = solidcraft_doc::weld_touch::touch_check(&parts, 0.05);
    println!("TOUCH {asked} points asked about, {told} told by formula, {} of those not as the kernel tells", wrong.len());
    for line in wrong.iter().take(12) {
        println!("TOUCH WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} answers differ from the kernel's", wrong.len());
    assert!(told * 2 > asked, "the formula tells too few to help: {told} of {asked}");
}

/// The joint's slow cuts saved as pairs of bodies (CUT_CASES names the folder), made one at a
/// time so that each file's name has the cut's own time.
#[test]
#[ignore = "writes the kernel's cases: needs Test_Frame.sc (TEST_FRAME) and CUT_CASES"]
fn frame_slow_cuts_saved() {
    let dir = std::env::var("CUT_CASES").expect("CUT_CASES names the folder");
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (_, clicks) = upper_picks(&parts);
    let roots = curved_joint_roots(&fillet_around(&[("a", 3.0)], "flat", clicks), &parts).expect("the clicks name a joint for the curved builder");
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    let size = Size { legs: [3.0 * std::f64::consts::SQRT_2; 2], finish: Finish::Flat };
    for r in &roots {
        let others: Vec<&Cover> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
        let joint =
            Joint { wall: parts[r.rest].1, wall_face: r.wall, edge: r.edge, seat: parts[r.below].1, seat_face: r.support_face, others: &others };
        if let Ok(sewn) = fillet_sewn(&joint, size) {
            let _ = sewn.trimmed(&others);
        }
    }
    let mut saved: Vec<String> = std::fs::read_dir(&dir)
        .expect("the folder reads")
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with("-bead.smb"))
        .collect();
    saved.sort();
    println!("APP {} slow cuts saved; the slowest: {:?}", saved.len(), saved.iter().rev().take(4).collect::<Vec<_>>());
    assert!(!saved.is_empty(), "no cut took over 100 ms");
}

/// How long he waits at the upper joint with his own clicks (one edge of each member): until the
/// beads show, until they are cut, and the same after a change of size. Reported, not judged, but
/// a change of size must not read the joint again: it gives the beads a fresh editor gives.
/// Every line starts with WAIT. Run on a quiet machine.
#[test]
#[ignore = "local timing probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_upper_joint_wait() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (_, clicks) = upper_picks(&parts);
    let throat = |a: f64| fillet_around(&[("a", a)], "flat", clicks.clone());
    let seconds = |started: Instant| started.elapsed().as_secs_f64();

    let started = Instant::now();
    let roots = curved_joint_roots(&throat(3.0), &parts).expect("the clicks name a joint for the curved builder");
    println!("WAIT {} clicks, {} bodies: the joint read in {:.2} s ({} roots)", clicks.len(), parts.len(), seconds(started), roots.len());
    let started = Instant::now();
    let _ = solidcraft_doc::weld_build::fillet_runs_closed(&throat(3.0), &parts);
    println!("WAIT the panel's own question whether the weld is a ring: {:.2} s", seconds(started));

    let concave = fillet_around(&[("a", 3.0), ("h", 1.0)], "concave", clicks.clone());
    let editor = WeldEdit::with_curved(true);
    for (what, s, editor, resized) in [
        ("flat a3, the first time", throat(3.0), &editor, false),
        ("flat a4, after a change of size", throat(4.0), &editor, true),
        ("concave a3 h1, the first time", concave, &WeldEdit::with_curved(true), false),
    ] {
        let task = editor.next_task();
        let started = Instant::now();
        let (shown, _) = task.draft_beads(&s, &parts).expect("beads to show");
        let show = seconds(started);
        let built = task.build(&s, &parts).expect("the weld builds");
        let all = seconds(started);
        println!(
            "WAIT {what}: {} solids shown after {show:.3} s; {} solids cut and checked after {all:.3} s in all",
            shown.len(),
            built.bodies.len()
        );
        if s.face == "concave" {
            println!(
                "WAIT against the triangle builder's {RUN_27:.0} s for this joint in this size (Run 27): shown {:.0} times sooner, cut and all {:.0} times sooner",
                RUN_27 / show,
                RUN_27 / all
            );
        }
        if resized {
            let (fresh, _) = WeldEdit::with_curved(true).next_task().draft_beads(&s, &parts).expect("beads to show");
            assert!(same(&volumes(&shown), &volumes(&fresh)), "a kept joint gives other beads than a fresh one");
        }
    }

    // The limit: every root alone on the machine. However many threads there are, the joint takes
    // as long as its slowest root, and on these threads no less than all the work shared out evenly.
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    for cover in &covers {
        let _ = cover.prepare();
    }
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let leg = |throat: f64| [throat * std::f64::consts::SQRT_2; 2];
    for (what, size) in [
        ("flat a3", Size { legs: leg(3.0), finish: Finish::Flat }),
        ("concave a3 h1", Size { legs: leg(4.0), finish: Finish::Concave { depth: 1.0 } }),
    ] {
        // each root: its name, then the ms to show it, the kernel's sewing in that, and its cuts
        let alone: Vec<(String, [f64; 3])> = roots
            .iter()
            .filter_map(|r| {
                let others: Vec<&Cover> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
                let joint = Joint {
                    wall: parts[r.rest].1,
                    wall_face: r.wall,
                    edge: r.edge,
                    seat: parts[r.below].1,
                    seat_face: r.support_face,
                    others: &others,
                };
                // (twice, the better one kept: the first may have to read a part)
                let sewn = [fillet_sewn(&joint, size).ok()?, fillet_sewn(&joint, size).ok()?];
                let sewn =
                    sewn.into_iter().min_by(|a, b| (a.bead.stats.trace + a.bead.stats.sew).total_cmp(&(b.bead.stats.trace + b.bead.stats.sew)))?;
                let st = sewn.bead.stats;
                Some((
                    format!("{} edge {}", parts[r.rest].0, r.edge),
                    [(st.trace + st.sew) * 1e3, st.sew * 1e3, sewn.trimmed(&others).stats.trim * 1e3],
                ))
            })
            .collect();
        for (stage, k) in [("to show", 0), ("the cuts", 2)] {
            let work: f64 = alone.iter().map(|(_, ms)| ms[k]).sum();
            let Some((name, ms)) = alone.iter().max_by(|a, b| a.1[k].total_cmp(&b.1[k])) else { continue };
            println!(
                "WAIT LIMIT {what}, {stage}: {work:.0} ms of work in all, {:.0} ms shared out on {threads} threads; the slowest root alone {:.0} ms ({name}); no less than {:.0} ms",
                work / threads as f64,
                ms[k],
                ms[k].max(work / threads as f64)
            );
        }
        let (sew, show) = alone.iter().fold((0.0, 0.0), |(s, t), (_, ms)| (s + ms[1], t + ms[0]));
        println!("WAIT LIMIT {what}: the kernel's sewing is {:.0} % of the work to show", 100.0 * sew / show);

        // The same work on more and fewer threads, the longest roots first as the app takes them.
        let joint = |r: &Root, covers: &[Cover]| {
            let others: Vec<&Cover> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
            let joint =
                Joint { wall: parts[r.rest].1, wall_face: r.wall, edge: r.edge, seat: parts[r.below].1, seat_face: r.support_face, others: &others };
            fillet_sewn(&joint, size).ok()
        };
        let mut queue: Vec<_> = roots.iter().filter_map(|r| Some((r, joint(r, &covers)?))).collect();
        queue.sort_by(|a, b| b.1.bead.stats.length.total_cmp(&a.1.bead.stats.length));
        let counts: Vec<usize> = [4, 6, 8, 12, 16, 24].into_iter().filter(|n| *n <= threads).collect();
        for &n in &counts {
            let started = Instant::now();
            let sewn = solidcraft_kernel::map_on_threads(&queue, n, |(r, _)| joint(r, &covers));
            let sewing = seconds(started);
            assert_eq!(sewn.into_iter().flatten().flatten().count(), queue.len());
            println!("WAIT THREADS {what}, sewn on {n}: {sewing:.3} s");
        }
        // Each root's own set of parts, closed beforehand: then no two beads share a part that
        // the kernel has to lock, and what is still slower than alone is not the lock.
        let own: Vec<Vec<Cover>> = solidcraft_kernel::map_on_threads(&queue, threads, |_| {
            let own: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
            for cover in &own {
                let _ = cover.prepare();
            }
            own
        })
        .into_iter()
        .flatten()
        .collect();
        assert_eq!(own.len(), queue.len());
        let items: Vec<usize> = (0..queue.len()).collect();
        for shared in [true, false] {
            for &n in &counts {
                let started = Instant::now();
                let cut = solidcraft_kernel::map_on_threads(&items, n, |&i| {
                    let (r, sewn) = &queue[i];
                    let set = if shared { &covers } else { &own[i] };
                    let others: Vec<&Cover> = set.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
                    sewn.trimmed(&others).stats.trim
                });
                let all = seconds(started);
                let each: Vec<f64> = cut.into_iter().flatten().collect();
                println!(
                    "WAIT THREADS {what}, cut on {n}, parts {}: {all:.3} s; {:.1} s of work, the slowest bead {:.3} s",
                    if shared { "shared" } else { "of each bead's own" },
                    each.iter().sum::<f64>(),
                    each.iter().copied().fold(0.0, f64::max)
                );
            }
        }
    }
}

/// The post and the brace of the upper joint as the panel starts out, All around off: their edges
/// picked one by one, and one edge of the brace alone; then the brace alone, all around. Each is
/// for the curved builder (they went to the triangle one, and OK waited for it), along the edges
/// picked and no others.
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_edges_picked_one_by_one_take_curved_beads() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (every, clicks) = upper_picks(&parts);
    let (post, brace) = ("Round Tube 38x1 (2)", "Rect Tube 40x40x3 (17)");
    let of = |picks: &[WeldPick], members: &[&str]| -> Vec<WeldPick> {
        picks.iter().filter(|p| p.body.as_deref().is_some_and(|b| members.contains(&b))).cloned().collect()
    };
    let mut wrong = Vec::new();
    for (what, picks, around) in [
        ("post and brace edge by edge", of(&every, &[post, brace]), false),
        ("one edge of the brace", of(&clicks, &[brace]), false),
        ("the brace alone, all around", of(&clicks, &[brace]), true),
    ] {
        assert!(!picks.is_empty(), "{what}: no edges to pick");
        let s = WeldSettings { all_around: around, ..fillet_around(&[("a", 3.0)], "standard", picks.clone()) };
        let Some(roots) = curved_joint_roots(&s, &parts) else {
            wrong.push(format!("{what}: not a joint for the curved builder"));
            continue;
        };
        let picked = |r: &Root| picks.iter().any(|p| p.index == Some(r.edge) && p.body.as_deref() == Some(parts[r.rest].0));
        if roots.is_empty() || (!around && !roots.iter().all(picked)) {
            wrong.push(format!("{what}: {} roots for {} picks, or along edges not picked", roots.len(), picks.len()));
        }
        let task = WeldEdit::with_curved(true).next_task();
        let started = Instant::now();
        let shown = task.draft_beads(&s, &parts).map_or(0, |(beads, _)| beads.len());
        let waited = started.elapsed().as_secs_f64();
        // (4 to 6 s on his machine, 16 Dec; a change that took a minute passed unseen)
        if waited > SLOW {
            wrong.push(format!("{what}: {waited:.0} s until a bead is shown"));
        }
        match task.build(&s, &parts) {
            Ok(built) => {
                if let Some(note) =
                    built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text).find(|note| note.starts_with("No bead on"))
                {
                    wrong.push(format!("{what}: {note}"));
                }
                println!(
                    "APP {what}: {} picks, {} roots; {shown} solids shown after {waited:.2} s, {} solids cut after {:.2} s in all",
                    picks.len(),
                    roots.len(),
                    built.bodies.len(),
                    started.elapsed().as_secs_f64()
                );
                for note in built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text) {
                    println!("APP {what}, told: {note}");
                }
            }
            Err(e) => wrong.push(format!("{what}: nothing built: {e}")),
        }
    }
    for line in &wrong {
        println!("APP WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} of the welds did not take curved beads", wrong.len());
}

/// The holes in the I-beam's flanges and web (his picks of 16 Dec): the slanted oval where a post
/// goes through a flange, and the window where a rail does. Every edge picked carries a root
/// (those on the far side of a slanted hole were taken for a tube's bore), and All around from one
/// edge of the oval is the oval (it went on through the hole's wall to the beam's other joints).
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_holes_in_a_beam_take_beads_all_round() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (beam, body) = *parts.iter().find(|p| p.0 == "Rect Tube 40x40x3 (15)").expect("the beam");
    let pick = |edge: usize| {
        let curve = body.edge_curve(edge).expect("a curve");
        let [a, b] = curve.interval();
        edge_pick(beam, edge, curve.point(0.5 * (a + b)).expect("a middle").into())
    };
    let (oval, window) = ([46, 47], [84, 86, 88, 116, 117, 118]);
    let mut wrong = Vec::new();
    for (what, picks, around, throat, expected) in [
        ("the oval, both edges", &oval[..], false, 3.0, &oval[..]),
        ("the oval, all around from both edges", &oval[..], true, 3.0, &oval[..]),
        ("the oval, all around from one edge", &oval[1..], true, 3.0, &oval[..]),
        ("the rail's window, six edges", &window[..], false, 1.0, &window[..]),
    ] {
        let s = WeldSettings { all_around: around, ..fillet_around(&[("a", throat)], "standard", picks.iter().map(|&e| pick(e)).collect()) };
        let Some(roots) = curved_joint_roots(&s, &parts) else {
            wrong.push(format!("{what}: not a joint for the curved builder"));
            continue;
        };
        let mut edges: Vec<usize> = roots.iter().map(|r| r.edge).collect();
        edges.sort_unstable();
        if edges != expected || roots.iter().any(|r| parts[r.rest].0 != beam) {
            wrong.push(format!("{what}: roots along edges {edges:?}, not {expected:?}"));
        }
        match WeldEdit::with_curved(true).next_task().build(&s, &parts) {
            Ok(built) => {
                println!("APP {what}: {} of {} edges have a root, {} solids", edges.len(), expected.len(), built.bodies.len());
                let notes: Vec<_> = built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text).collect();
                for note in &notes {
                    println!("APP {what}, told: {note}");
                }
                // (beads that touch are joined into one: item 18)
                if built.bodies.is_empty() {
                    wrong.push(format!("{what}: no solids for {} edges", expected.len()));
                }
            }
            Err(e) => wrong.push(format!("{what}: nothing built: {e}")),
        }
    }
    // Ends: one edge's two ends are free and are shaped; the oval closes and has none.
    // (edge 116 ends at the post: an end that another part stands at is shaped as well; one edge
    // of the oval ends where the next, not picked, goes on)
    for (what, edges, free) in [
        ("one edge of the window", &window[1..2], true),
        ("the window's edge up to the post", &window[3..4], true),
        ("the window, six edges", &window[..], true),
        ("a quarter of the oval", &oval[1..], true),
        ("the oval", &oval[..], false),
    ] {
        let sizes = ["square", "tapered", "rounded"].map(|ends| {
            let s = WeldSettings {
                ends: ends.into(),
                all_around: false,
                ..fillet_around(&[("a", 3.0)], "flat", edges.iter().map(|&e| pick(e)).collect())
            };
            WeldEdit::with_curved(true).next_task().build(&s, &parts).map_or(f64::NAN, |built| volumes(&built.bodies).iter().sum::<f64>())
        });
        let [square, tapered, rounded] = sizes;
        println!("APP ends, {what}: square {square:.1} mm3, tapered {tapered:.1}, rounded {rounded:.1}");
        let right = if free { tapered < rounded && rounded < square } else { same(&[tapered, rounded], &[square, square]) };
        if !right {
            wrong.push(format!("{what}: its ends are not shaped as they should be"));
        }
    }
    // His picture of 16 Dec, 16:40: the diagonal tube welded all around from one edge, and the
    // Weld panel's concave face with rounded ends made the bead all but disappear. Every face and
    // every choice of ends gives a bead on every root, of a volume near the square-ended one's.
    let (_, tube) = *parts.iter().find(|p| p.0 == "Rect Tube 40x40x3 (18)").expect("the diagonal tube");
    let curve = tube.edge_curve(2).expect("a curve");
    let [a, b] = curve.interval();
    let pick = vec![edge_pick("Rect Tube 40x40x3 (18)", 2, curve.point(0.5 * (a + b)).expect("a middle").into())];
    let mut plain: Option<(usize, f64)> = None;
    for (face, ends) in
        [("standard", "square"), ("standard", "rounded"), ("standard", "tapered"), ("concave", "square"), ("concave", "rounded"), ("flat", "rounded")]
    {
        let s = WeldSettings { ends: ends.into(), all_around: true, ..fillet_around(&[("a", 3.0), ("h", 1.0)], face, pick.clone()) };
        let what = format!("the diagonal all around, {face} {ends}");
        let task = WeldEdit::with_curved(true).next_task();
        let (shown, shown_volume) = task.draft_beads(&s, &parts).map_or((0, 0.0), |(beads, _)| (beads.len(), volumes(&beads).iter().sum()));
        match task.build(&s, &parts) {
            Ok(built) => {
                let volume: f64 = volumes(&built.bodies).iter().sum();
                println!("APP {what}: {shown} solids of {shown_volume:.1} mm3 shown first; {} solids, {volume:.1} mm3 built", built.bodies.len());
                for note in built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text) {
                    println!("APP {what}, told: {note}");
                    if note.starts_with("No bead on") {
                        wrong.push(format!("{what}: {note}"));
                    }
                }
                match plain {
                    None => plain = Some((built.bodies.len(), volume)),
                    Some((count, whole)) => {
                        // (a cut can leave a bead in two; beads that touch are joined into one)
                        if built.bodies.is_empty() || volume < 0.6 * whole || shown_volume < 0.6 * whole {
                            wrong.push(format!("{what}: {} solids of {volume:.1} mm3 ({shown} of {shown_volume:.1} shown first) against {count} of {whole:.1} square and standard", built.bodies.len()));
                        }
                    }
                }
            }
            Err(e) => wrong.push(format!("{what}: nothing built: {e}")),
        }
    }
    // His pictures of 16 Dec, 10:10: a mitred rail corner, whose weld runs out to flush at both ends,
    // and the diagonal tube's long edge on a rail's rounded corner. Every choice of ends is another
    // bead, and each is built whole.
    for (what, member, edges) in
        [("a mitred corner", "Rect Tube 40x40x3 (9)", &[24, 25, 26][..]), ("the diagonal on the rail", "Rect Tube 40x40x3 (18)", &[2][..])]
    {
        let (_, body) = *parts.iter().find(|p| p.0 == member).expect("the member");
        let picks: Vec<WeldPick> = edges
            .iter()
            .map(|&edge| {
                let curve = body.edge_curve(edge).expect("a curve");
                let [a, b] = curve.interval();
                edge_pick(member, edge, curve.point(0.5 * (a + b)).expect("a middle").into())
            })
            .collect();
        let mut sizes = Vec::new();
        for ends in ["square", "tapered", "rounded"] {
            let s = WeldSettings { ends: ends.into(), all_around: false, ..fillet_around(&[("a", 3.0)], "standard", picks.clone()) };
            match WeldEdit::with_curved(true).next_task().build(&s, &parts) {
                Ok(built) => {
                    for note in built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text) {
                        println!("APP ends, {what}, {ends}, told: {note}");
                    }
                    if built.bodies.is_empty() {
                        wrong.push(format!("{what}, {ends}: no solids for {} edges", edges.len()));
                    }
                    sizes.push(volumes(&built.bodies).iter().sum::<f64>());
                }
                Err(e) => wrong.push(format!("{what}, {ends}: nothing built: {e}")),
            }
        }
        println!("APP ends, {what}: square, tapered, rounded {sizes:.1?} mm3");
        let apart = |a: f64, b: f64| (a - b).abs() > 1.0;
        if !matches!(sizes[..], [s, t, r] if apart(s, t) && apart(s, r) && t < r) {
            wrong.push(format!("{what}: the choice of ends makes no difference"));
        }
    }
    for line in &wrong {
        println!("APP WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} of the holes did not take their beads", wrong.len());
}

/// What a bead's drawing took up to 16 Dec, 13:47, for every line of it: whether each point lies on
/// or in one of the weld's other beads. Kept here to be timed beside what it takes now.
fn lines_in_others(mesh: &solidcraft_geom::Mesh, others: &[&solidcraft_geom::Mesh]) -> usize {
    const TOUCH: f64 = 0.05;
    let box_of = |m: &solidcraft_geom::Mesh| m.positions.iter().fold((m.positions[0], m.positions[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let others: Vec<_> = others.iter().map(|m| (*m, box_of(m))).collect();
    let on_or_in = |m: &solidcraft_geom::Mesh, p: Vec3| {
        let mut nearest = (f64::INFINITY, false);
        for t in &m.triangles {
            let [a, b, c] = t.map(|k| m.positions[k as usize]);
            let off = p - solidcraft_geom::compare::closest_on_triangle(p, a, b, c);
            if off.len() < nearest.0 {
                nearest = (off.len(), off.dot((b - a).cross(c - a)) < 0.0);
            }
        }
        nearest.0 <= TOUCH || nearest.1
    };
    let joined = |p: Vec3| {
        others.iter().any(|&(m, (lo, hi))| {
            let gap = (lo - p).max(p - hi);
            gap.x <= TOUCH && gap.y <= TOUCH && gap.z <= TOUCH && on_or_in(m, p)
        })
    };
    let hidden = |line: &&Vec<Vec3>| line.len() > 1 && line.windows(2).all(|w| joined((w[0] + w[1]) * 0.5)) && line.iter().all(|&p| joined(p));
    mesh.edges.iter().filter(hidden).count()
}

/// The post on two tubes (his pictures of 16 Dec, 13:50): where one bead ends and the next begins
/// both have the same toe, also where the tube under them changes; and the lines drawn on the beads
/// run across them, from toe to toe, and not along.
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_post_on_two_tubes_is_one_weld() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (post, body) = *parts.iter().find(|p| p.0 == "Round Tube 38x1").expect("the post");
    let edges = [0, 11, 10, 9, 12, 1];
    let curves = edges.map(|e| body.edge_curve(e).expect("a curve"));
    let picks = edges
        .iter()
        .zip(&curves)
        .map(|(&e, c)| edge_pick(post, e, c.point(0.5 * (c.interval()[0] + c.interval()[1])).expect("a middle").into()))
        .collect();
    let s = WeldSettings { all_around: false, ..fillet_around(&[("a", 3.0)], "standard", picks) };
    let axis = Vec3::new(80.5, 162.8243, 0.0);
    let out = |p: Vec3| Vec3::new(p.x - axis.x, p.y - axis.y, 0.0);
    let started = Instant::now();
    let (shown, notes) = WeldEdit::with_curved(true).next_task().draft_beads(&s, &parts).expect("beads to show");
    println!("APP post: {} solids shown after {:.2} s", shown.len(), started.elapsed().as_secs_f64());
    let mut wrong: Vec<String> = Vec::new();
    for note in &notes {
        println!("APP post, told: {note}");
    }
    let corners: Vec<Vec<Vec3>> = shown
        .iter()
        .map(|b| (0..b.edge_count()).filter_map(|e| b.edge_curve(e)).flat_map(|c| c.interval().map(|u| c.point(u))).flatten().collect())
        .collect();
    let mut ends: Vec<Vec3> = Vec::new();
    for p in curves.iter().flat_map(|c| c.interval().map(|u| c.point(u).expect("an end"))) {
        if !ends.iter().any(|q| (*q - p).len() < 1e-3) {
            ends.push(p);
        }
    }
    for p in ends {
        let Some(round) = Vec3::Z.cross(out(p)).normalized() else { continue };
        // each bead that ends here: its corner in this section furthest out from the post
        let toes: Vec<Vec3> = corners
            .iter()
            .filter(|c| c.iter().any(|q| (*q - p).len() < 1e-3))
            .filter_map(|c| {
                c.iter()
                    .copied()
                    .filter(|q| (*q - p).len() < 7.0 && (*q - p).dot(round).abs() < 1e-3)
                    .max_by(|a, b| out(*a).len().total_cmp(&out(*b).len()))
            })
            .collect();
        let apart = toes.iter().flat_map(|a| toes.iter().map(move |b| (*a - *b).len())).fold(0.0, f64::max);
        println!("APP post, at [{:.2}, {:.2}]: {} beads meet, their toes {apart:.6} mm apart", p.x, p.y, toes.len());
        if toes.len() != 2 || apart > 1e-3 {
            wrong.push(format!("at [{:.2}, {:.2}] {} beads' toes lie {apart:.3} mm apart", p.x, p.y, toes.len()));
        }
    }
    // without its section lines a bead keeps its outline alone
    let outline = |b: &Body| {
        let mesh = b.mesh(&solidcraft_kernel::MeshTolerance::display_of(b.size())).expect("a mesh");
        let lines = |sections: bool| {
            let drawn = solidcraft_doc::weld_contact::bead_mesh(&mesh, sections);
            (0..drawn.edges.len()).filter(|&e| drawn.shaded_edge_visible(e)).count()
        };
        (lines(false), lines(true))
    };
    let counted: Vec<(usize, usize)> = shown.iter().map(outline).collect();
    println!("APP post, lines of each bead, outline only and with its sections: {counted:?}");
    if counted.iter().any(|(less, all)| less > all || *less == 0) || counted.iter().all(|(less, all)| less == all) {
        wrong.push("the section lines do not go when they are turned off".into());
    }
    // what the panel asks before it shows or builds anything
    for picks in 1..=edges.len() {
        let line = s.picks["line"].iter().take(picks).cloned().collect();
        let some = WeldSettings { picks: [("line".to_owned(), line)].into_iter().collect(), ..s.clone() };
        let started = Instant::now();
        let closed = solidcraft_doc::weld_build::fillet_runs_closed(&some, &parts);
        let asked = started.elapsed().as_secs_f64();
        let started = Instant::now();
        let beads = WeldEdit::with_curved(true).next_task().draft_beads(&some, &parts).map_or(0, |(beads, _)| beads.len());
        println!(
            "APP post, {picks} edges picked: whether it is a ring ({closed}) told in {asked:.2} s; {beads} solids shown after {:.2} s",
            started.elapsed().as_secs_f64()
        );
    }
    let mut inside = 0;
    for (k, b) in shown.iter().enumerate() {
        let mesh = b.mesh(&solidcraft_kernel::MeshTolerance::display_of(b.size())).expect("a mesh");
        let drawn = solidcraft_doc::weld_contact::bead_mesh(&mesh, true);
        let visible = (0..drawn.edges.len()).filter(|&e| drawn.shaded_edge_visible(e)).count();
        // the lines within the bead's own face: both faces at one face out of the weld the same way
        // there (at a toe or an end they do not, and on a leg they face into a part)
        let normal = |face: u32, p: Vec3| {
            let corners = drawn.triangles.iter().zip(&drawn.tri_face).filter(|(_, f)| **f == face).flat_map(|(t, _)| *t);
            corners.map(|i| i as usize).find(|&i| (drawn.positions[i] - p).len() < 1e-5).map(|i| drawn.normals[i])
        };
        let within: Vec<usize> = (0..drawn.edges.len())
            .filter(|&e| {
                let (&[a, b], Some(&p)) = (drawn.edge_faces[e].as_slice(), drawn.edges[e].first()) else { return false };
                let (Some(m), Some(n)) = (normal(a, p), normal(b, p)) else { return false };
                let outward = out(p).normalized().unwrap_or(Vec3::ZERO) + Vec3::Z;
                m.dot(n) > 0.9 && (m + n).dot(outward) > 0.0
            })
            .collect();
        let sections: Vec<&Vec<Vec3>> = within.iter().filter(|&&e| drawn.shaded_edge_visible(e)).map(|&e| &drawn.edges[e]).collect();
        println!(
            "APP post, bead {k}: {visible} of {} lines drawn; {} lines lie within its face, {} of them drawn",
            drawn.edges.len(),
            within.len(),
            sections.len()
        );
        inside += sections.len();
        for line in sections {
            let (Some(&p), Some(&q)) = (line.first(), line.last()) else { continue };
            let along = Vec3::Z.cross(out((p + q) * 0.5)).normalized().zip((q - p).normalized()).map_or(0.0, |(round, way)| round.dot(way).abs());
            if along > 0.5 {
                wrong.push(format!("bead {k}: a line along it is drawn, from {p:?} to {q:?}"));
            }
        }
    }
    if inside == 0 {
        wrong.push("no line is drawn where a section ends within a bead".into());
    }
    for line in &wrong {
        println!("APP WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} faults in the post's weld", wrong.len());
}

/// The post's foot on the frame's two lower tubes (part 27, TF5b): its six foot edges picked, a3.
/// The south edge's bead came out in two, 4.5 mm apart round the post's south point (x 78.2 to
/// 82.7), over the lower tube that ends flush with the rail. Each root's bead as sewn and as cut,
/// with every notice and where each solid reaches: what stops it there. Reported, not judged.
/// Run with TEST_FRAME naming g25.sc (the post is "Round Tube 38x1").
#[test]
#[ignore = "local probe: needs the part 27 frame (TEST_FRAME = g25.sc)"]
fn frame_post_foot_beads_told() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (post, body) = *parts.iter().find(|p| p.0 == "Round Tube 38x1").expect("the post");
    let picks: Vec<WeldPick> = [3, 4, 5, 6, 7, 8]
        .map(|e| {
            let c = body.edge_curve(e).expect("a curve");
            edge_pick(post, e, c.point(0.5 * (c.interval()[0] + c.interval()[1])).expect("a middle").into())
        })
        .to_vec();
    let s = WeldSettings { all_around: false, ..fillet_around(&[("a", 3.0)], "standard", picks) };
    let roots = curved_joint_roots(&s, &parts).expect("a joint for the curved builder");
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    let size = Size { legs: [3.0 * std::f64::consts::SQRT_2; 2], finish: Finish::Convex { height: 0.3 } };
    for (r, ends) in roots.iter().zip(curved_joint_ends(&s, &parts, &roots)) {
        let others: Vec<(usize, &Cover)> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).collect();
        let cutters: Vec<&Cover> = others.iter().map(|(_, c)| *c).collect();
        let joint =
            Joint { wall: parts[r.rest].1, wall_face: r.wall, edge: r.edge, seat: parts[r.below].1, seat_face: r.support_face, others: &cutters };
        let what = format!("FOOT edge {} on {} face {}, ends {:?} seats {:?}", r.edge, parts[r.below].0, r.support_face, ends.shapes, ends.seats);
        let sewn = match fillet_sewn_ended(&joint, size, &ends) {
            Ok(sewn) => sewn,
            Err(e) => {
                println!("{what}: not built: {e}");
                continue;
            }
        };
        let cut = sewn.trimmed(&cutters);
        for (stage, made) in [("sewn", &sewn.bead.bodies), ("cut", &cut.bodies)] {
            let solids: Vec<String> = made
                .iter()
                .map(|b| {
                    let [x0, y0, _, x1, y1, _] = reach(std::slice::from_ref(b));
                    format!("{:.1} mm3 x {x0:.2}..{x1:.2} y {y0:.2}..{y1:.2}", b.volume_at(1e-6).unwrap_or(f64::NAN))
                })
                .collect();
            println!("{what}, {stage}: {solids:?}");
        }
        for note in &cut.notices {
            let part = note
                .split("part ")
                .nth(1)
                .and_then(|n| n.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| others.get(n))
                .map_or("", |(n, _)| parts[*n].0);
            println!("{what}, told: {note} {part}");
        }
    }
}

/// His weld of 16 Dec, 16:40, edge by edge and not all around: the diagonal tube's edges at the
/// rails' inside corner with the rails' own mitre. With a concave face and rounded ends the bead all
/// but disappeared. Each root's bead is followed from its sewing through its cuts, in every face and
/// with every choice of ends: none may lose most of what it has with square ends.
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_corner_picked_edge_by_edge_keeps_its_beads() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let picks: Vec<WeldPick> = [(18, 2), (18, 3), (18, 4), (10, 4), (10, 10)]
        .into_iter()
        .map(|(tube, edge)| {
            let name = format!("Rect Tube 40x40x3 ({tube})");
            let (_, body) = *parts.iter().find(|p| p.0 == name).expect("the tube");
            let curve = body.edge_curve(edge).expect("a curve");
            let [a, b] = curve.interval();
            edge_pick(&name, edge, curve.point(0.5 * (a + b)).expect("a middle").into())
        })
        .collect();
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    let mut wrong = Vec::new();
    for (face, size) in [
        ("standard", Size { legs: [3.0 * std::f64::consts::SQRT_2; 2], finish: Finish::Convex { height: 0.3 } }),
        ("concave", Size { legs: [4.0 * std::f64::consts::SQRT_2; 2], finish: Finish::Concave { depth: 1.0 } }),
    ] {
        let mut square: Vec<f64> = Vec::new();
        for ends in ["square", "tapered", "rounded"] {
            let s = WeldSettings { ends: ends.into(), all_around: false, ..fillet_around(&[("a", 3.0), ("h", 1.0)], face, picks.clone()) };
            let roots = curved_joint_roots(&s, &parts).expect("a joint for the curved builder");
            let mut kept = Vec::new();
            for (k, (r, shape)) in roots.iter().zip(curved_joint_ends(&s, &parts, &roots)).enumerate() {
                let others: Vec<(usize, &Cover)> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).collect();
                let cutters: Vec<&Cover> = others.iter().map(|(_, c)| *c).collect();
                let joint = Joint {
                    wall: parts[r.rest].1,
                    wall_face: r.wall,
                    edge: r.edge,
                    seat: parts[r.below].1,
                    seat_face: r.support_face,
                    others: &cutters,
                };
                let what = format!("corner, {face} {ends}, {} edge {} on {}", parts[r.rest].0, r.edge, parts[r.below].0);
                let sewn = match fillet_sewn_ended(&joint, size, &shape) {
                    Ok(sewn) => sewn,
                    Err(e) => {
                        println!("APP {what}: not built: {e}");
                        wrong.push(format!("{what}: not built: {e}"));
                        kept.push(0.0);
                        continue;
                    }
                };
                let cut = sewn.trimmed(&cutters);
                let (before, after): (f64, f64) = (volumes(&sewn.bead.bodies).iter().sum(), volumes(&cut.bodies).iter().sum());
                println!(
                    "APP {what}: ends {:?}, {:.1} mm long, {before:.1} mm3 sewn in {}, {after:.1} left in {} after the cuts ({:.2} s)",
                    shape.shapes,
                    sewn.bead.stats.length,
                    sewn.bead.bodies.len(),
                    cut.bodies.len(),
                    cut.stats.trim
                );
                for note in &cut.notices {
                    let part = note
                        .split("part ")
                        .nth(1)
                        .and_then(|n| n.split(|c: char| !c.is_ascii_digit()).next())
                        .and_then(|n| n.parse::<usize>().ok())
                        .and_then(|n| others.get(n))
                        .map_or("", |(n, _)| parts[*n].0);
                    println!("APP   told: {} {part}", note.chars().take(170).collect::<String>());
                }
                if let Some(&whole) = square.get(k)
                    && after < 0.4 * whole
                {
                    wrong.push(format!("{what}: {after:.1} mm3 left of the {whole:.1} it has with square ends"));
                }
                kept.push(after);
            }
            if ends == "square" {
                square = kept;
            }
        }
    }
    for line in &wrong {
        println!("APP WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} beads of the corner are lost", wrong.len());
}

/// The upper joint with every body of the design given, as the app gives them: the app's beads
/// are the builder's own along the same roots, in three faces, with a bead on every root and no
/// long wait. What else is told is reported, not judged.
#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_upper_joint_as_the_app_builds_it() {
    let (names, bodies) = frame();
    let parts: Vec<(&str, &Body)> = names.iter().map(String::as_str).zip(&bodies).collect();
    let (every, _) = upper_picks(&parts);

    let leg = |throat: f64| [throat * std::f64::consts::SQRT_2; 2];
    let mut wrong = Vec::new();
    for (what, face, size) in [
        ("flat a3", "flat", Size { legs: leg(3.0), finish: Finish::Flat }),
        ("concave a3 h1", "concave", Size { legs: leg(4.0), finish: Finish::Concave { depth: 1.0 } }),
        ("standard a3 (the panel's own face, 0.3 proud)", "standard", Size { legs: leg(3.0), finish: Finish::Convex { height: 0.1 * 3.0 } }),
    ] {
        let s = fillet_around(&[("a", 3.0), ("h", 1.0)], face, every.clone());
        let Some(roots) = curved_joint_roots(&s, &parts) else {
            wrong.push(format!("{what}: not a joint for the curved builder"));
            continue;
        };
        let task = WeldEdit::with_curved(true).next_task();
        let started = Instant::now();
        let shown = task.draft_beads(&s, &parts).map_or_else(Vec::new, |(beads, _)| beads);
        let waited = started.elapsed().as_secs_f64();
        let started = Instant::now();
        let built = match task.build(&s, &parts) {
            Ok(built) => built,
            Err(e) => {
                wrong.push(format!("{what}: the app built nothing: {e}"));
                continue;
            }
        };
        println!(
            "APP {what}: {} roots; {} solids shown after {waited:.2} s, {} solids cut after {:.2} s more (the joint is read again and every bead checked in that)",
            roots.len(),
            shown.len(),
            built.bodies.len(),
            started.elapsed().as_secs_f64()
        );
        // (1.4 to 1.9 s on his machine, 16 Dec)
        if waited > SLOW {
            wrong.push(format!("{what}: {waited:.0} s until a bead is shown"));
        }
        for note in built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text) {
            println!("APP {what}, told: {note}");
            if note.starts_with("No bead on") {
                wrong.push(format!("{what}: {note}"));
            }
        }
        // What the window's own thread does with the beads once they are built, and what it did.
        let started = Instant::now();
        let meshes: Vec<_> = built.bodies.iter().filter_map(|b| b.mesh(&solidcraft_kernel::MeshTolerance::display_of(b.size())).ok()).collect();
        let meshed = started.elapsed().as_secs_f64();
        let started = Instant::now();
        let drawn: usize = meshes.iter().map(|m| solidcraft_doc::weld_contact::bead_mesh(m, true).edges.len()).sum();
        let now = started.elapsed().as_secs_f64();
        let started = Instant::now();
        let hidden: usize = (0..meshes.len())
            .map(|i| lines_in_others(&meshes[i], &meshes.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, m)| m).collect::<Vec<_>>()))
            .sum();
        println!(
            "APP {what}, drawn: {} beads meshed in {meshed:.2} s; made ready to draw in {now:.2} s ({drawn} lines); run 9 also looked for lines inside other beads, {:.2} s more ({hidden} found)",
            meshes.len(),
            started.elapsed().as_secs_f64()
        );
        let (sewn, cut) = straight(&parts, &roots, size, &s);
        for (stage, app, own) in [("shown", volumes(&shown), volumes(&sewn)), ("cut", volumes(&built.bodies), volumes(&cut))] {
            if same(&app, &own) {
                println!("APP {what}, {stage}: the builder's own {} solids, {:.1} mm3 in all", own.len(), own.iter().sum::<f64>());
            } else {
                wrong.push(format!(
                    "{what}, {stage}: {} solids of {:.3} mm3 from the app, {} of {:.3} from the builder",
                    app.len(),
                    app.iter().sum::<f64>(),
                    own.len(),
                    own.iter().sum::<f64>()
                ));
            }
        }
    }
    for line in &wrong {
        println!("APP WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} differences between the app's beads and the builder's", wrong.len());
}
