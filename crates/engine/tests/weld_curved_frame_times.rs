//! Local probe (pg-test-frame, never committed): what the curved-face bead builder takes on
//! Test_Frame's upper joint, and how much of that is the kernel's. Every root, flat and concave
//! (throat 3, dipped 1), twice: one at a time (the work itself) and all at once on the machine's
//! threads (the wait), each time with the bead as sewn (what can be shown at once) apart from
//! its cuts at the other parts. Then where the kernel says its time went, and what the kernel
//! charges a bead at the least: the limit a faster builder runs into.
//!
//! A report, not a check: it passes when every root was tried. Every line starts with TIME.
//! Run on a quiet machine:
//! `cargo test -p solidcraft-engine --test weld_curved_frame_times -- --ignored --nocapture` (the engine's tests turn the kernel's timers on)
//! (the model from TEST_FRAME; without the feature the kernel's own table is left out).

use std::f64::consts::SQRT_2;
use std::time::Instant;

use solidcraft_kernel::Body;
use solidcraft_weld_curved::{Bead, Cover, Finish, Joint, Refusal, Sewn, Size, fillet_sewn};

/// Every root together in round 9, one at a time on a quiet machine, flat and concave (ms): what
/// "times sooner" is counted from.
const ROUND_9: [f64; 2] = [19_932.2, 29_141.7];
/// The most threads the kernel runs one piece of work on (`solidcraft-smlib`, `MOST_RUNNING`'s
/// note: "an operation runs on at most 16 threads").
const THREADS: usize = 16;
/// What the kernel took to cut a ring of 6 faces by one tube wall (ms), in the limit probe of
/// round 1 (`notes\pg-frame-curved-1-limit.log`, "exact faces, kernel revolve"): a yardstick, not
/// a floor (round 11 cut a straight bead in 21 ms).
const LEAST_CUT: f64 = 211.79;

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

/// Member `number` of Test_Frame, as test_frame_probe.rs numbers them.
fn member<'a>(names: &'a [String], bodies: &'a [Body], number: usize) -> Option<(&'a str, &'a Body)> {
    let (stock, suffix) = if (11..=14).contains(&number) { ("Round Tube 38x1", number - 10) } else { ("Rect Tube 40x40x3", number) };
    let name = if suffix == 1 { stock.to_owned() } else { format!("{stock} ({suffix})") };
    let i = names.iter().position(|n| n == &name)?;
    Some((names[i].as_str(), bodies.get(i)?))
}

/// The three numbers `x` that best give `y = x[0] * row[0] + x[1] * row[1] + x[2] * row[2]` over
/// all rows (least squares); `None` where the rows do not tell the three apart.
fn fit3(rows: &[[f64; 3]], y: &[f64]) -> Option<[f64; 3]> {
    let mut a = [[0.0_f64; 4]; 3];
    for (row, &v) in rows.iter().zip(y) {
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += row[i] * row[j];
            }
            a[i][3] += row[i] * v;
        }
    }
    for i in 0..3 {
        let pivot = (i..3).max_by(|&p, &q| a[p][i].abs().total_cmp(&a[q][i].abs()))?;
        a.swap(i, pivot);
        let lead = a[i];
        if !(lead[i].abs() > 1e-12) {
            return None;
        }
        for (k, row) in a.iter_mut().enumerate() {
            if k != i {
                let f = row[i] / lead[i];
                for (x, l) in row[i..].iter_mut().zip(&lead[i..]) {
                    *x -= f * l;
                }
            }
        }
    }
    Some([a[0][3] / a[0][0], a[1][3] / a[1][1], a[2][3] / a[2][2]])
}

/// How many cuts a bead's notices name.
fn cuts(bead: &Bead) -> usize {
    bead.notices.iter().filter(|n| n.starts_with("cut off at the outer skin")).count()
}

#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_upper_times() {
    let path = std::env::var("TEST_FRAME").expect("TEST_FRAME names the model");
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).expect("the model reads");
    let model = file.model.or(file.stale).expect("the model has geometry");
    let names = body_names(&model.records, model.bodies.len());
    // brace 17, post 12, rails 9 and 10, then the members crossing the brace's bead
    let parts: Vec<(&str, &Body)> =
        [17, 12, 9, 10, 15, 16, 18].iter().map(|&n| member(&names, &model.bodies, n).expect("a Test_Frame member")).collect();
    let roots = solidcraft_doc::weld_build::fillet_joint_roots(&parts, [80.5, -137.18, 420.0], 85.0);
    assert!(!roots.is_empty(), "no roots at the upper joint");
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    for cover in &covers {
        // (A hollow that will not close is named by the other probe: here it only costs time.)
        let _ = cover.prepare();
    }
    let others: Vec<Vec<&Cover>> =
        roots.iter().map(|r| covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect()).collect();
    let joints: Vec<Joint> = roots
        .iter()
        .zip(&others)
        .map(|(r, others)| Joint {
            wall: parts[r.rest].1,
            wall_face: r.wall,
            edge: r.edge,
            seat: parts[r.below].1,
            seat_face: r.support_face,
            others,
        })
        .collect();
    let here = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = here.min(THREADS);
    println!("TIME upper joint: {} roots on {} members; {here} threads here, {threads} used at once", roots.len(), parts.len());
    solidcraft_profile::set_enabled(true);

    let leg = |throat: f64| throat * SQRT_2;
    let sizes = [
        ("flat a3", Size { legs: [leg(3.0); 2], finish: Finish::Flat }),
        ("concave a3 h1", Size { legs: [leg(4.0); 2], finish: Finish::Concave { depth: 1.0 } }),
    ];
    // What the kernel's sewing took for each bead, against its faces and its curves' pieces, and
    // each root's cuts: the kernel's price list.
    let (mut priced, mut sews): (Vec<[f64; 3]>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut cheapest: Option<(f64, String)> = None;
    let (mut cuts_made, mut cuts_took, mut quickest_cut) = (0usize, 0.0_f64, f64::INFINITY);
    let mut tried = 0usize;
    for (k, (label, size)) in sizes.into_iter().enumerate() {
        // One at a time: the work itself, with the kernel's own timers on.
        let before = solidcraft_profile::mark();
        let started = Instant::now();
        let sewn: Vec<Result<Sewn, Refusal>> = joints.iter().map(|j| fillet_sewn(j, size)).collect();
        let shown = started.elapsed().as_secs_f64() * 1e3;
        let while_sewing = before.report();
        let before = solidcraft_profile::mark();
        let started = Instant::now();
        let cut: Vec<Option<Bead>> = sewn.iter().zip(&joints).map(|(s, j)| s.as_ref().ok().map(|s| s.trimmed(j.others))).collect();
        let cutting = started.elapsed().as_secs_f64() * 1e3;
        let while_cutting = before.report();
        tried += sewn.len();

        let ok: Vec<(usize, &Sewn)> = sewn.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref().ok()?))).collect();
        let read: f64 = ok.iter().map(|(_, s)| s.bead.stats.trace * 1e3).sum();
        let sew: f64 = ok.iter().map(|(_, s)| s.bead.stats.sew * 1e3).sum();
        let made: usize = cut.iter().flatten().map(cuts).sum();
        println!(
            "TIME {label}, one at a time: {} of {} roots sewn; shown after {shown:.0} ms (this builder's reading and fitting {read:.0}, the kernel's sewing {sew:.0}); the cuts at the other parts {cutting:.0} ms more ({made} cuts, {:.0} ms a cut); {:.0} ms in all (round 9: {:.0})",
            ok.len(),
            roots.len(),
            cutting / made.max(1) as f64,
            shown + cutting,
            ROUND_9[k]
        );
        for (i, s) in &ok {
            let st = s.bead.stats;
            let trim = cut.get(*i).and_then(Option::as_ref).map_or(0.0, |b| b.stats.trim * 1e3);
            let n = cut.get(*i).and_then(Option::as_ref).map_or(0, cuts);
            println!(
                "TIME   {label} root {i:02}: {} faces, {} segments, {} pieces, {:.1} mm | read {:.1} ms ({} sections), sew {:.1}, cut {trim:.1} ({n} cuts)",
                st.faces,
                st.segments,
                st.pieces,
                st.length,
                st.trace * 1e3,
                st.sections,
                st.sew * 1e3
            );
            // The curves a segment has are as many as its faces (each leg piece and each strip
            // of the bead's face lies between two of them), less the two flat ends of a stretch.
            let curves = (st.faces as f64 - 2.0 * st.spans as f64) / st.segments.max(1) as f64;
            priced.push([1.0, st.faces as f64, st.pieces as f64 * curves]);
            sews.push(st.sew * 1e3);
            if cheapest.as_ref().is_none_or(|(least, _)| st.sew * 1e3 < *least) {
                cheapest = Some((st.sew * 1e3, format!("{label} root {i:02}, {} faces, {} pieces a curve", st.faces, st.pieces)));
            }
            if n > 0 {
                cuts_made += n;
                cuts_took += trim;
                quickest_cut = quickest_cut.min(trim / n as f64);
            }
        }
        let mut slow: Vec<(f64, usize)> = ok.iter().map(|(i, s)| ((s.bead.stats.trace + s.bead.stats.sew) * 1e3, *i)).collect();
        slow.sort_by(|a, b| b.0.total_cmp(&a.0));
        let slowest: Vec<String> = slow.iter().take(4).map(|(ms, i)| format!("root {i:02} {ms:.0} ms")).collect();
        println!("TIME {label}, the slowest to show, one at a time: {}", slowest.join(", "));

        // All at once: the wait. The longest roots first, so that none of them starts last and
        // holds up the rest (a root's length is known before anything is built).
        let long = |i: usize| sewn.get(i).and_then(|s| s.as_ref().ok()).map_or(0.0, |s| s.bead.stats.length);
        let mut order: Vec<usize> = (0..joints.len()).collect();
        order.sort_by(|&a, &b| long(b).total_cmp(&long(a)));
        let queue: Vec<(usize, &Joint<'_>)> = order.iter().filter_map(|&i| Some((i, joints.get(i)?))).collect();
        // On as many threads as the kernel runs one piece of work on, and on every one there is.
        let runs = if here > THREADS { vec![THREADS, here] } else { vec![here] };
        for threads in runs {
            let started = Instant::now();
            let sewn_at_once = solidcraft_kernel::map_on_threads(&queue, threads, |(_, j)| fillet_sewn(j, size));
            let shown_at_once = started.elapsed().as_secs_f64() * 1e3;
            let waiting: Vec<(usize, &Sewn, &Joint<'_>)> =
                queue.iter().zip(&sewn_at_once).filter_map(|((i, j), s)| Some((*i, s.as_ref()?.as_ref().ok()?, *j))).collect();
            let started = Instant::now();
            let cut_at_once = solidcraft_kernel::map_on_threads(&waiting, threads, |(_, s, j)| s.trimmed(j.others));
            let cutting_at_once = started.elapsed().as_secs_f64() * 1e3;
            // The same beads as one at a time: as many faces sewn, as many solids left by the cuts.
            let same_sewn = queue.iter().zip(&sewn_at_once).filter(|((i, _), b)| match (sewn.get(*i), b) {
                (Some(Ok(a)), Some(Ok(b))) => a.bead.stats.faces == b.bead.stats.faces && a.bead.bodies.len() == b.bead.bodies.len(),
                (Some(Err(_)), Some(Err(_))) => true,
                _ => false,
            });
            let same_cut = waiting.iter().zip(&cut_at_once).filter(|((i, ..), b)| match (cut.get(*i).and_then(Option::as_ref), b) {
                (Some(a), Some(b)) => a.bodies.len() == b.bodies.len(),
                _ => false,
            });
            println!(
                "TIME {label}, all at once on {threads} threads: shown after {shown_at_once:.0} ms; the cuts {cutting_at_once:.0} ms more; {:.0} ms in all; {} of {} roots sewn as they were one at a time, {} of {} cut as they were",
                shown_at_once + cutting_at_once,
                same_sewn.count(),
                sewn.len(),
                same_cut.count(),
                waiting.len()
            );
            println!(
                "TIME {label}, against round 9's {:.0} ms for every root, on {threads} threads: shown {:.0} times sooner, cut and all {:.1} times sooner; one at a time shown {:.1} times sooner, cut and all {:.2} times",
                ROUND_9[k],
                ROUND_9[k] / shown_at_once.max(1e-9),
                ROUND_9[k] / (shown_at_once + cutting_at_once).max(1e-9),
                ROUND_9[k] / shown.max(1e-9),
                ROUND_9[k] / (shown + cutting).max(1e-9)
            );
        }
        for (what, report) in [("sewing", &while_sewing), ("cutting", &while_cutting)] {
            println!(
                "TIME {label}, where the time went while {what}, one at a time (the kernel's own timers; self ms is a row's own time, less what it called):"
            );
            for line in report.table(16).lines() {
                println!("TIME     {line}");
            }
        }
    }

    // The limit: what the kernel charges, whatever builder hands it the faces.
    match fit3(&priced, &sews) {
        Some([bead, face, piece]) => println!(
            "TIME the kernel's price for sewing, from {} beads: {bead:.2} ms a bead, {face:.2} ms a face, {piece:.3} ms a piece of a curve; the cheapest bead sewn: {} ms ({})",
            sews.len(),
            cheapest.as_ref().map_or_else(|| "?".to_string(), |(ms, _)| format!("{ms:.1}")),
            cheapest.as_ref().map_or("none", |(_, what)| what.as_str())
        ),
        None => println!("TIME the kernel's price for sewing could not be told from {} beads", sews.len()),
    }
    // (Round 11's line took the probe's ring for the least a cut can cost. It is not: a straight
    // bead of 5 faces was cut in 21 ms.)
    println!(
        "TIME the kernel's price for a cut: {:.0} ms a cut over {cuts_made} cuts, the quickest {quickest_cut:.0} ms (a simple bead); the limit probe's ring of 6 faces cut by one tube wall took {LEAST_CUT:.0} ms (round 1)",
        cuts_took / cuts_made.max(1) as f64
    );
    assert_eq!(tried, 2 * roots.len(), "every root is tried in both sizes");
}
